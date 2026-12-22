//! Harness types (plan 18.C, #1585): a library object naming an ordered
//! set of members, each a net, a bus in notation, or another harness
//! type, so types nest (`MCU_IO = {SPI, I2C, LED[1..3]}`).
//! `library/harnesses/<id>.json`, kind `ryueda.harness`, in a project's
//! own library or a library project's; a block's harness names its type
//! as `<id>` (its own library's) or `<alias>/<id>`.
//!
//! A type's leaves are the nets it carries, each by its path: a net
//! member by its name, a bus member by each of its members' names beside
//! its siblings (`LED[1..3]` gives `LED1`…`LED3`), a nested type's leaves
//! after its member's name and a dot (`SPI.SCK`).

use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KIND: &str = "ryueda.harness";
pub const FORMAT: u64 = 1;
/// The folder under a library's `library/`.
pub const FOLDER: &str = "harnesses";
/// The deepest nesting read: far past any real harness, and a bound on
/// work.
pub const MAX_DEPTH: usize = 16;
/// The most leaves a type carries: a bound on work.
pub const MAX_LEAVES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberKind {
    Net,
    Bus,
    Harness,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub name: String,
    pub kind: MemberKind,
    /// A bus's notation (its name when absent), or a harness type's
    /// reference (`<id>`, `<alias>/<id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Type {
    pub name: String,
    pub members: Vec<Member>,
}

/// Every type a project reads, by key (`<alias>/<id>`, `self/<id>` for
/// its own library's).
pub type Types = BTreeMap<String, Type>;

fn invalid(message: impl Into<String>) -> Fault {
    Fault::error(Code::HarnessInvalid, message)
}

impl Type {
    /// This type's own faults, each at its pointer: no members, a name not
    /// one line of 1 to 60 characters, a duplicate member, a bus member
    /// whose notation names no members, a harness member with no type.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        let line = |s: &str| (1..=60).contains(&s.chars().count()) && !s.contains(['\n', '.']);
        if !line(&self.name) {
            out.push(
                invalid("a harness type's name is one line of 1 to 60 characters, no dot")
                    .with("pointer", "/name"),
            );
        }
        if self.members.is_empty() {
            out.push(invalid("a harness type has at least one member").with("pointer", "/members"));
        }
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, m) in self.members.iter().enumerate() {
            let at = format!("/members/{i}");
            // A bus member with no `of` is named by its notation, whose
            // range may hold dots (`CS[0..1]`): its leaves carry none.
            let notation = m.kind == MemberKind::Bus
                && m.of.is_none()
                && crate::busname::members(&m.name, &BTreeMap::new()).is_some();
            let named = if notation {
                (1..=60).contains(&m.name.chars().count()) && !m.name.contains('\n')
            } else {
                line(&m.name)
            };
            if !named {
                out.push(
                    invalid("a member's name is one line of 1 to 60 characters, no dot")
                        .with("pointer", format!("{at}/name")),
                );
            }
            if let Some(j) = seen.insert(m.name.as_str(), i) {
                out.push(
                    invalid(format!("{} is member {j} already", m.name))
                        .with("pointer", format!("{at}/name")),
                );
            }
            match m.kind {
                MemberKind::Net if m.of.is_some() => out
                    .push(invalid("a net member has no `of`").with("pointer", format!("{at}/of"))),
                MemberKind::Bus => {
                    let text = m.of.as_deref().unwrap_or(&m.name);
                    if crate::busname::members(text, &BTreeMap::new()).is_none() {
                        out.push(
                            invalid(format!("{text} isn't bus notation (D[0..7], {{SDA SCL}})"))
                                .with("pointer", format!("{at}/of")),
                        );
                    }
                }
                MemberKind::Harness if m.of.as_deref().is_none_or(|o| ref_parts(o).is_none()) => {
                    out.push(
                        invalid("a harness member names its type: <id> or <alias>/<id>")
                            .with("pointer", format!("{at}/of")),
                    )
                }
                _ => {}
            }
        }
        out
    }
}

/// A type reference's alias (if any) and ID; `None` when it isn't one.
fn ref_parts(r: &str) -> Option<(Option<&str>, &str)> {
    let (alias, id) = match r.split_once('/') {
        Some((a, i)) => (Some(a), i),
        None => (None, r),
    };
    Id::parse(id, "harness").ok()?;
    if let Some(a) = alias
        && a != crate::project::SELF
    {
        Id::parse(a, "library").ok()?;
    }
    Some((alias, id))
}

/// The key a reference `r`, written in library `from`, names.
pub fn resolve(from: &str, r: &str) -> String {
    match r.split_once('/') {
        Some(_) => r.to_owned(),
        None => format!("{from}/{r}"),
    }
}

/// A key's alias: `self` for the project's own library.
fn alias_of(key: &str) -> &str {
    key.split_once('/').map_or(crate::project::SELF, |(a, _)| a)
}

/// Type reference `ty`, as a harness of block `_block` names it, as one
/// key for every project: `<alias>/<id>` for a library's, `self/<id>` for
/// the project's own. Same-named types of different libraries differ.
pub fn type_key(_p: &Project, _block: &Id, ty: &str) -> String {
    resolve(crate::project::SELF, ty)
}

/// Every type the project's libraries hold that reads, by key.
pub fn types_of(p: &Project) -> Types {
    let mut out = Types::new();
    for (alias, lib) in p.libraries.iter() {
        let Ok(lib) = lib else { continue };
        for (id, t) in &lib.harnesses {
            if let Ok(t) = &t.item {
                out.insert(format!("{alias}/{id}"), t.clone());
            }
        }
    }
    out
}

fn cycle_error(path: &[String], again: &str) -> Error {
    let mut cycle: Vec<String> = path
        .iter()
        .skip_while(|k| k.as_str() != again)
        .cloned()
        .collect();
    cycle.push(again.to_owned());
    Error::new(
        Code::HarnessInvalid,
        format!("harness types nest in a cycle: {}", cycle.join(" → ")),
    )
    .with("harness", again)
    .with("cycle", cycle)
}

/// Type `key`'s leaves' paths, nested types expanded in order.
pub fn leaves(types: &Types, key: &str) -> Result<Vec<String>> {
    fn walk(
        types: &Types,
        key: &str,
        prefix: &str,
        seen: &mut Vec<String>,
        out: &mut Vec<String>,
    ) -> Result<()> {
        if seen.iter().any(|k| k == key) {
            return Err(cycle_error(seen, key));
        }
        if seen.len() >= MAX_DEPTH {
            return Err(Error::new(
                Code::HarnessInvalid,
                format!("harness types nest deeper than {MAX_DEPTH}"),
            )
            .with("harness", key));
        }
        let t = types.get(key).ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("harness type {key} isn't in the library"),
            )
            .with("harness", key)
        })?;
        seen.push(key.to_owned());
        let join = |x: &str| match prefix {
            "" => x.to_owned(),
            p => format!("{p}.{x}"),
        };
        for m in &t.members {
            match m.kind {
                MemberKind::Net => out.push(join(&m.name)),
                MemberKind::Bus => {
                    let text = m.of.as_deref().unwrap_or(&m.name);
                    let ms = crate::busname::members(text, &BTreeMap::new()).ok_or_else(|| {
                        Error::new(Code::HarnessInvalid, format!("{text} isn't bus notation"))
                            .with("harness", key)
                    })?;
                    out.extend(ms.iter().map(|x| join(x)));
                }
                MemberKind::Harness => {
                    let of = m.of.as_deref().unwrap_or_default();
                    let next = resolve(alias_of(key), of);
                    walk(types, &next, &join(&m.name), seen, out)?;
                }
            }
            if out.len() > MAX_LEAVES {
                return Err(Error::new(
                    Code::HarnessInvalid,
                    format!("a harness type carries at most {MAX_LEAVES} nets"),
                )
                .with("harness", key));
            }
        }
        seen.pop();
        Ok(())
    }
    let mut out = Vec::new();
    walk(types, key, "", &mut Vec::new(), &mut out)?;
    // Two members' leaves of one path (a bus `A[0..1]` beside a net `A0`).
    let mut sorted: Vec<&String> = out.iter().collect();
    sorted.sort();
    if let Some(w) = sorted.windows(2).find(|w| w[0] == w[1]) {
        return Err(Error::new(
            Code::HarnessInvalid,
            format!("two members of {key} carry {}", w[0]),
        )
        .with("harness", key));
    }
    Ok(out)
}

/// The faults of nesting, by type key, for the types whose own
/// ([`Type::check`], the library's load reports them) are clean: what a
/// type's leaves can't be read for (a cycle, at the member it passes
/// through; a type that isn't there; two leaves of one path).
pub fn check_all(types: &Types) -> Vec<(String, Fault)> {
    let mut out = Vec::new();
    for (key, t) in types {
        if !t.check().is_empty() {
            continue;
        }
        if let Err(e) = leaves(types, key) {
            // At the first member whose type's leaves can't be read (a
            // cycle passes through it), else the members.
            let pointer = t
                .members
                .iter()
                .position(|m| {
                    m.kind == MemberKind::Harness
                        && leaves(
                            types,
                            &resolve(alias_of(key), m.of.as_deref().unwrap_or_default()),
                        )
                        .is_err()
                })
                .map_or_else(|| "/members".to_owned(), |i| format!("/members/{i}/of"));
            let mut f =
                Fault::error(Code::HarnessInvalid, e.message.clone()).with("pointer", pointer);
            f.error.details = merge(f.error.details, &e.details);
            out.push((key.clone(), f));
        }
    }
    out
}

/// `a`'s details with `b`'s keys added.
fn merge(mut a: serde_json::Value, b: &serde_json::Value) -> serde_json::Value {
    if let (Some(a), Some(b)) = (a.as_object_mut(), b.as_object()) {
        for (k, v) in b {
            a.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ty(name: &str, members: &[(&str, &str, Option<&str>)]) -> Type {
        Type {
            name: name.into(),
            members: members
                .iter()
                .map(|(n, k, of)| Member {
                    name: (*n).into(),
                    kind: serde_json::from_value(json!(k)).unwrap(),
                    of: of.map(String::from),
                })
                .collect(),
        }
    }

    #[test]
    fn types_nest_and_flatten_to_leaves() {
        let spi = ty(
            "SPI",
            &[
                ("SCK", "net", None),
                ("MOSI", "net", None),
                ("MISO", "net", None),
                ("CS", "bus", Some("CS[0..1]")),
            ],
        );
        let i2c = ty("I2C", &[("SDA", "net", None), ("SCL", "net", None)]);
        let io = ty(
            "MCU_IO",
            &[
                ("SPI", "harness", Some("spi")),
                ("I2C", "harness", Some("i2c")),
                ("LED", "bus", Some("LED[1..3]")),
            ],
        );
        let types = Types::from([
            ("self/spi".into(), spi),
            ("self/i2c".into(), i2c),
            ("self/mcu_io".into(), io),
        ]);
        let got = leaves(&types, "self/mcu_io").unwrap();
        assert_eq!(
            got,
            [
                "SPI.SCK", "SPI.MOSI", "SPI.MISO", "SPI.CS0", "SPI.CS1", "I2C.SDA", "I2C.SCL",
                "LED1", "LED2", "LED3"
            ]
        );
        assert!(check_all(&types).is_empty());
    }

    #[test]
    fn a_cycle_is_invalid_at_its_pointer() {
        let a = ty("A", &[("B", "harness", Some("b"))]);
        let b = ty("B", &[("A", "harness", Some("a"))]);
        let types = Types::from([("self/a".into(), a), ("self/b".into(), b)]);
        let f = check_all(&types);
        assert_eq!(f.len(), 2, "{f:?}");
        let (key, first) = &f[0];
        assert_eq!(key, "self/a");
        assert_eq!(first.error.code, Code::HarnessInvalid);
        assert_eq!(first.error.details["pointer"], "/members/0/of");
        assert_eq!(
            first.error.details["cycle"],
            json!(["self/a", "self/b", "self/a"])
        );
    }

    #[test]
    fn member_names_are_unique_and_kinds_say_what_they_need() {
        let t = ty("X", &[("A", "net", None), ("A", "net", None)]);
        let f = t.check();
        assert_eq!(f[0].error.code, Code::HarnessInvalid);
        assert_eq!(f[0].error.details["pointer"], "/members/1/name");
        let t = ty("X", &[("B", "bus", Some("nope")), ("H", "harness", None)]);
        let pointers: Vec<String> = t
            .check()
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(pointers, ["/members/0/of", "/members/1/of"]);
        // Two members carrying one leaf.
        let t = ty("Y", &[("A", "bus", Some("A[0..1]")), ("A0", "net", None)]);
        let types = Types::from([("self/y".into(), t)]);
        assert!(leaves(&types, "self/y").is_err());
    }

    #[test]
    fn a_library_types_reference_resolves_in_its_library() {
        let spi = ty("SPI", &[("SCK", "net", None)]);
        let io = ty("IO", &[("SPI", "harness", Some("spi"))]);
        let types = Types::from([("acme/spi".into(), spi), ("acme/io".into(), io)]);
        assert_eq!(leaves(&types, "acme/io").unwrap(), ["SPI.SCK"]);
        // Not the project's own `spi`.
        assert!(leaves(&types, "self/io").is_err());
    }
}
