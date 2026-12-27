//! Typed JSON inputs (ryueda 15.C, design 1366 phase 7): what a JSON-valued
//! flag or a request's params hold, read through `serde_path_to_error` so a
//! fault names the field at fault (`/ops/0/pad/kind`), what was wanted and,
//! for an unknown name, the names known.
//!
//! The wire is unchanged: each type serializes to the JSON it reads, and the
//! code that applied the JSON before applies the same JSON now.

use crate::error::{Code, Error, Result};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, DeserializeOwned, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt;

thread_local! {
    /// The path inside an internally tagged op whose fields failed
    /// ([`nested`]): `serde_path_to_error` can't see into the content such
    /// an op is buffered as, so [`nested`] leaves it here for [`fault`].
    static INNER: RefCell<String> = const { RefCell::new(String::new()) };
}

/// `value` read as a `T`; a fault points below `at` (the param's pointer,
/// `/ops`).
pub fn read<T: DeserializeOwned>(value: serde_json::Value, at: &str) -> Result<T> {
    INNER.with(|i| i.borrow_mut().clear());
    serde_path_to_error::deserialize(value).map_err(|e| fault(&e, at, "", Code::InvalidParam))
}

/// A request's params read from the wire: a fault is `invalid_document`,
/// as it was, now with its pointer below the params.
pub fn read_request<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    INNER.with(|i| i.borrow_mut().clear());
    // `{"method", "params"}`: the pointer is the params', in the message
    // and the details alike.
    serde_path_to_error::deserialize(value)
        .map_err(|e| fault(&e, "", "/params", Code::InvalidDocument))
}

/// An internally tagged op's fields (`{"op": "add", …}` less its `op`) read
/// as a `T`, keeping the path inside them for [`fault`].
pub fn nested<T: DeserializeOwned>(value: serde_json::Value) -> std::result::Result<T, String> {
    let taken = INNER.with(|i| std::mem::take(&mut *i.borrow_mut()));
    debug_assert!(taken.is_empty(), "a nested read began with a path left");
    serde_path_to_error::deserialize(value).map_err(|e| {
        let below = INNER.with(|i| std::mem::take(&mut *i.borrow_mut()));
        let path = format!("{}{below}", pointer_of(e.path()));
        INNER.with(|i| *i.borrow_mut() = path);
        message(e.inner())
    })
}

/// A JSON pointer for a `serde_path_to_error` path (`ops[0].pad` is
/// `/ops/0/pad`).
fn pointer_of(path: &serde_path_to_error::Path) -> String {
    use serde_path_to_error::Segment;
    let mut out = String::new();
    for seg in path.iter() {
        match seg {
            Segment::Seq { index } => out.push_str(&format!("/{index}")),
            Segment::Map { key } => {
                out.push('/');
                out.push_str(&key.replace('~', "~0").replace('/', "~1"));
            }
            // An externally tagged variant (`{"all": [...]}`): its name is
            // the key in the JSON. Internally tagged ops never make one.
            Segment::Enum { variant } => {
                out.push('/');
                out.push_str(&variant.replace('~', "~0").replace('/', "~1"));
            }
            Segment::Unknown => {}
        }
    }
    out
}

/// serde_json's message without its position (`… at line 1 column 9`).
fn message(e: &serde_json::Error) -> String {
    let text = e.to_string();
    match text.rfind(" at line ") {
        Some(i) => text[..i].to_owned(),
        None => text,
    }
}

/// An unknown field's message names the keys it may be as a list an
/// agent reads ("it takes at, rotation, size, hidden"), not serde's
/// backquoted "expected one of"; anything else is as serde said it.
fn plain(msg: &str, known: &[String]) -> String {
    match msg.find(", expected ") {
        Some(i) if msg.starts_with("unknown field ") && !known.is_empty() => {
            format!("{}; it takes {}", &msg[..i], known.join(", "))
        }
        _ => msg.to_owned(),
    }
}

/// The names in serde's "expected one of `a`, `b`" or "expected `a` or `b`".
fn names_after(text: &str, marker: &str) -> Vec<String> {
    let Some(i) = text.find(marker) else {
        return Vec::new();
    };
    text[i + marker.len()..]
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The error for a fault read below `at`, `strip` taken off the front of
/// its path (a request's `/params`): its pointer, what was wanted and,
/// for an unknown field or variant, the names known.
fn fault(
    e: &serde_path_to_error::Error<serde_json::Error>,
    at: &str,
    strip: &str,
    code: Code,
) -> Error {
    let msg = message(e.inner());
    let below = INNER.with(|i| std::mem::take(&mut *i.borrow_mut()));
    let path = format!("{}{below}", pointer_of(e.path()));
    let path = match path.strip_prefix(strip) {
        Some(rest) if !strip.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            rest.to_owned()
        }
        _ => path,
    };
    let mut pointer = format!("{at}{path}");
    let quoted = |m: &str| m.split('`').nth(1).map(str::to_owned);
    // An unknown field is in the path already; a missing one isn't.
    let named = msg
        .strip_prefix("unknown field ")
        .or_else(|| msg.strip_prefix("missing field "))
        .and_then(quoted);
    if let Some(field) = named
        && !pointer.ends_with(&format!("/{field}"))
    {
        pointer = format!("{pointer}/{field}");
    }
    let said = plain(&msg, &names_after(&msg, ", expected "));
    let mut err = Error::new(
        code,
        if pointer.is_empty() {
            said
        } else {
            format!("{pointer}: {said}")
        },
    )
    .with(
        "pointer",
        if pointer.is_empty() {
            "/".to_owned()
        } else {
            pointer
        },
    );
    let known = names_after(&msg, ", expected ");
    if msg.starts_with("unknown field") || msg.starts_with("unknown variant") {
        if !known.is_empty() {
            err = err.with("known", known);
        }
    } else if let Some(i) = msg.find(", expected ") {
        err = err.with("wanted", msg[i + ", expected ".len()..].to_owned());
    } else if msg.starts_with("missing field") {
        err = err.with("wanted", "the field");
    }
    err
}

/// A length: whole nanometres, or a quantity with a unit (`"0.5 mm"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Length {
    Nm(i64),
    Text(String),
}

impl JsonSchema for Length {
    fn schema_name() -> Cow<'static, str> {
        "Length".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A length: whole nanometres, or a quantity with a unit (nm, um, mm, cm, m, mil, in, ft), such as \"0.5 mm\".",
            "type": ["integer", "string"],
            "examples": [250000, "0.25 mm"]
        })
    }
}

impl<'de> Deserialize<'de> for Length {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Length, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Length;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("whole nanometres or a quantity such as \"0.5 mm\"")
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> std::result::Result<Length, E> {
                Ok(Length::Nm(n))
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> std::result::Result<Length, E> {
                i64::try_from(n)
                    .map(Length::Nm)
                    .map_err(|_| E::custom("a length past i64's nanometres"))
            }
            fn visit_str<E: de::Error>(self, s: &str) -> std::result::Result<Length, E> {
                Ok(Length::Text(s.to_owned()))
            }
        }
        d.deserialize_any(V)
    }
}

/// An angle: whole millidegrees, or degrees with their unit (`"90 deg"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Angle {
    Mdeg(i64),
    Text(String),
}

impl JsonSchema for Angle {
    fn schema_name() -> Cow<'static, str> {
        "Angle".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An angle: whole millidegrees, or degrees such as \"90 deg\".",
            "type": ["integer", "string"],
            "examples": [90000, "90 deg"]
        })
    }
}

impl<'de> Deserialize<'de> for Angle {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Angle, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Angle;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("whole millidegrees or degrees such as \"90 deg\"")
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> std::result::Result<Angle, E> {
                Ok(Angle::Mdeg(n))
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> std::result::Result<Angle, E> {
                i64::try_from(n)
                    .map(Angle::Mdeg)
                    .map_err(|_| E::custom("an angle past i64's millidegrees"))
            }
            fn visit_str<E: de::Error>(self, s: &str) -> std::result::Result<Angle, E> {
                Ok(Angle::Text(s.to_owned()))
            }
        }
        d.deserialize_any(V)
    }
}

/// A whole number, or its text (`"3"`), as the walkers read counts:
/// their ranges are the walkers' to judge, with their own messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Whole {
    N(i64),
    Text(String),
}

impl JsonSchema for Whole {
    fn schema_name() -> Cow<'static, str> {
        "Whole".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A whole number, or its text.",
            "type": ["integer", "string"],
            "examples": [3, "3"]
        })
    }
}

impl<'de> Deserialize<'de> for Whole {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Whole, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Whole;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a whole number")
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> std::result::Result<Whole, E> {
                Ok(Whole::N(n))
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> std::result::Result<Whole, E> {
                i64::try_from(n)
                    .map(Whole::N)
                    .map_err(|_| E::custom("a number past i64"))
            }
            fn visit_str<E: de::Error>(self, s: &str) -> std::result::Result<Whole, E> {
                Ok(Whole::Text(s.to_owned()))
            }
        }
        d.deserialize_any(V)
    }
}

/// Typed items as the JSON the code that applies them reads: each type
/// serializes to exactly what it read.
pub fn values<T: Serialize>(items: &[T]) -> Vec<serde_json::Value> {
    items
        .iter()
        .map(|t| serde_json::to_value(t).expect("inputs serialize"))
        .collect()
}

/// `--ops`: a list, or one object read as a list of one (design 1366's
/// one `--ops` convention), so every call made before 15.C still works.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Ops<T>(pub Vec<T>);

impl<T> Default for Ops<T> {
    fn default() -> Ops<T> {
        Ops(Vec::new())
    }
}

impl<T> Ops<T> {
    /// No ops: what a request leaves off the wire.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<T: JsonSchema> JsonSchema for Ops<T> {
    fn schema_name() -> Cow<'static, str> {
        format!("Ops_{}", T::schema_name()).into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let one = g.subschema_for::<T>();
        json_schema!({
            "description": "A list of ops; one op alone is read as a list of one.",
            "anyOf": [{"type": "array", "items": one}, one]
        })
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ops<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Ops<T>, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = Ops<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list of ops, or one op")
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Ops<T>, A::Error> {
                let mut out = Vec::new();
                while let Some(t) = seq.next_element()? {
                    out.push(t);
                }
                Ok(Ops(out))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<Ops<T>, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(|t| Ops(vec![t]))
            }
        }
        d.deserialize_any(V(std::marker::PhantomData))
    }
}

/// An ask a command takes one of (`board route`, `pair`, `track edit`,
/// `drawing edit`): one object, or a list of exactly one; a second is
/// refused at its index.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct One<T>(pub T);

impl<T: JsonSchema> JsonSchema for One<T> {
    fn schema_name() -> Cow<'static, str> {
        format!("One_{}", T::schema_name()).into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let one = g.subschema_for::<T>();
        json_schema!({
            "description": "One ask, or a list of exactly one; use `ryueda batch` for several.",
            "anyOf": [one, {"type": "array", "items": one, "minItems": 1, "maxItems": 1}]
        })
    }
}

/// What stands for a second ask: always refused, at its own index.
struct NoSecond;

impl<'de> Deserialize<'de> for NoSecond {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<NoSecond, D::Error> {
        IgnoredAny::deserialize(d)?;
        Err(de::Error::custom(
            "this command takes one ask; use `ryueda batch` for several",
        ))
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for One<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<One<T>, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = One<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("one ask, or a list of one")
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<One<T>, A::Error> {
                let Some(t) = seq.next_element()? else {
                    return Err(de::Error::invalid_length(0, &self));
                };
                if seq.next_element::<NoSecond>()?.is_some() {
                    unreachable!("NoSecond never reads");
                }
                Ok(One(t))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> std::result::Result<One<T>, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(One)
            }
        }
        d.deserialize_any(V(std::marker::PhantomData))
    }
}

/// An object, or the word `none` that takes a field off (`--band none`,
/// `--limits none`); `none` serializes back as itself, so the code that
/// applies it reads `"none"` as before.
#[derive(Clone, Debug, PartialEq)]
pub enum OrNone<T> {
    None,
    Some(T),
}

impl<T: Serialize> Serialize for OrNone<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            OrNone::None => s.serialize_str("none"),
            OrNone::Some(t) => t.serialize(s),
        }
    }
}

impl<T: JsonSchema> JsonSchema for OrNone<T> {
    fn schema_name() -> Cow<'static, str> {
        format!("OrNone_{}", T::schema_name()).into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let one = g.subschema_for::<T>();
        json_schema!({
            "description": "An object, or \"none\" to take it off.",
            "anyOf": [one, {"const": "none"}]
        })
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OrNone<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<OrNone<T>, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = OrNone<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object, or \"none\"")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> std::result::Result<OrNone<T>, E> {
                if s == "none" {
                    Ok(OrNone::None)
                } else {
                    Err(E::invalid_value(de::Unexpected::Str(s), &self))
                }
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                map: A,
            ) -> std::result::Result<OrNone<T>, A::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(OrNone::Some)
            }
        }
        d.deserialize_any(V(std::marker::PhantomData))
    }
}

/// Deserialize for an internally tagged op enum (`{"op": "add", …}`) whose
/// variants each hold a struct of their fields: the fields are read with
/// [`nested`], so a fault inside them keeps its path. Serialize and
/// JsonSchema are derived with `#[serde(tag = "op")]` as usual.
#[macro_export]
macro_rules! tagged_ops {
    ($ty:ident { $($name:literal => $var:ident),* $(,)? }) => {
        impl<'de> serde::Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                use serde::de::Error as _;
                let mut m = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
                let op = match m.remove("op") {
                    Some(serde_json::Value::String(s)) => s,
                    Some(_) => return Err(D::Error::custom("invalid type: op, expected an op's name")),
                    None => return Err(D::Error::missing_field("op")),
                };
                match op.as_str() {
                    $($name => $crate::input::nested(serde_json::Value::Object(m))
                        .map($ty::$var)
                        .map_err(D::Error::custom),)*
                    other => {
                        $crate::input::at_op();
                        Err(D::Error::unknown_variant(other, &[$($name),*]))
                    }
                }
            }
        }
    };
}

/// [`tagged_ops!`] for a tag other than `op`: a contour's edges
/// (`{"type": "line", …}`), a stackup's layers (`{"kind": "copper", …}`),
/// a board drawing (`{"type": "text", …}`). A fault in the tag points at it.
#[macro_export]
macro_rules! tagged_by {
    ($ty:ident, $tag:literal { $($name:literal => $var:ident),* $(,)? }) => {
        impl<'de> serde::Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                use serde::de::Error as _;
                let mut m = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
                let name = match m.remove($tag) {
                    Some(serde_json::Value::String(s)) => s,
                    Some(_) => {
                        $crate::input::at_tag($tag);
                        return Err(D::Error::custom(concat!(
                            "invalid type: ", $tag, ", expected one of its names"
                        )));
                    }
                    None => return Err(D::Error::missing_field($tag)),
                };
                match name.as_str() {
                    $($name => $crate::input::nested(serde_json::Value::Object(m))
                        .map($ty::$var)
                        .map_err(D::Error::custom),)*
                    other => {
                        $crate::input::at_tag($tag);
                        Err(D::Error::unknown_variant(other, &[$($name),*]))
                    }
                }
            }
        }
    };
}

/// An optional field given, `null` refused (`#[serde(default,
/// deserialize_with = "given")]`): where a walker copied a `null` into a
/// file's fields, which never read it, `null` is no absence.
pub fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// A field where `null` differs from absent (`#[serde(default,
/// deserialize_with = "nullable")]` on an `Option<Option<T>>`): absent is
/// `None`, and `null` is `Some(None)`, which serializes back as `null`.
/// [`Nullable`] is the same as an enum of its own.
pub fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// An op's optional field: left out (kept as it is), `null` (taken off),
/// or given. A field holding one is `#[serde(default, skip_serializing_if
/// = "Nullable::is_absent")]`, so it writes back as it was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Nullable<T> {
    #[default]
    Absent,
    Null,
    Given(T),
}

impl<T> Nullable<T> {
    /// Left out: what its field's `skip_serializing_if` skips.
    pub fn is_absent(&self) -> bool {
        matches!(self, Nullable::Absent)
    }
}

impl<T: Serialize> Serialize for Nullable<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Nullable::Given(t) => t.serialize(s),
            // `Absent` is skipped by its field's `skip_serializing_if`.
            Nullable::Absent | Nullable::Null => s.serialize_none(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Nullable<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(d)? {
            Some(t) => Nullable::Given(t),
            None => Nullable::Null,
        })
    }
}

impl<T: JsonSchema> JsonSchema for Nullable<T> {
    fn schema_name() -> Cow<'static, str> {
        format!("Nullable_{}", T::schema_name()).into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let t = g.subschema_for::<T>();
        json_schema!({
            "description": "Left out, it is kept; null takes it off.",
            "anyOf": [t, {"type": "null"}]
        })
    }
}

/// An unknown op name's pointer is its `op` field's.
pub fn at_op() {
    INNER.with(|i| *i.borrow_mut() = "/op".to_owned());
}

/// An unknown or mistyped tag's pointer is its own field's (`/type`).
pub fn at_tag(tag: &str) {
    INNER.with(|i| *i.borrow_mut() = format!("/{tag}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An unknown field's message lists the keys as an agent reads them
    /// (main's `ops_merge_a_field_key_by_key`), and `known` still has them.
    #[test]
    fn an_unknown_field_names_the_keys_it_takes() {
        let e = read::<crate::board::asks::FieldPlace>(json!({"height": 1}), "/f").unwrap_err();
        assert_eq!(
            e.message,
            "/f/height: unknown field `height`; it takes at, rotation, size, hidden, mirrored"
        );
        assert_eq!(
            e.details["known"],
            json!(["at", "rotation", "size", "hidden", "mirrored"])
        );
        assert_eq!(e.details["pointer"], "/f/height");
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Pad {
        kind: Kind,
        size: Length,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(rename_all = "snake_case")]
    enum Kind {
        Smd,
        Through,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Add {
        pad: Pad,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Remove {
        id: String,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
    #[serde(tag = "op", rename_all = "snake_case")]
    enum Op {
        Add(Add),
        Remove(Remove),
    }
    tagged_ops!(Op { "add" => Add, "remove" => Remove });

    fn err(v: serde_json::Value) -> Error {
        read::<Ops<Op>>(v, "/ops").unwrap_err()
    }

    #[test]
    fn a_fault_inside_a_tagged_op_keeps_its_path() {
        let e = err(
            json!([{"op": "remove", "id": "a"}, {"op": "add", "pad": {"kind": "smt", "size": 1}}]),
        );
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["pointer"], "/ops/1/pad/kind");
        assert_eq!(e.details["known"], json!(["smd", "through"]));
        let e = err(json!([{"op": "add", "pad": {"kind": "smd", "size": 1, "zz": 2}}]));
        assert_eq!(e.details["pointer"], "/ops/0/pad/zz");
        assert_eq!(e.details["known"], json!(["kind", "size"]));
        let e = err(json!([{"op": "add", "pad": {"kind": "smd", "size": true}}]));
        assert_eq!(e.details["pointer"], "/ops/0/pad/size");
        assert_eq!(
            e.details["wanted"],
            "whole nanometres or a quantity such as \"0.5 mm\""
        );
        let e = err(json!([{"op": "addd"}]));
        assert_eq!(e.details["pointer"], "/ops/0/op");
        assert_eq!(e.details["known"], json!(["add", "remove"]));
        let e = err(json!([{"pad": {}}]));
        assert_eq!(e.details["pointer"], "/ops/0/op");
    }

    #[test]
    fn a_lone_op_is_a_list_of_one_and_round_trips() {
        let v = json!({"op": "add", "pad": {"kind": "through", "size": "0.5 mm"}});
        let ops: Ops<Op> = read(v.clone(), "/ops").unwrap();
        assert_eq!(ops.0.len(), 1);
        assert_eq!(serde_json::to_value(&ops).unwrap(), json!([v]));
    }

    #[test]
    fn one_ask_refuses_a_second_at_its_index() {
        let e = read::<One<Remove>>(json!([{"id": "a"}, {"id": "b"}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
        assert!(
            e.message.contains("use `ryueda batch` for several"),
            "{}",
            e.message
        );
        let one: One<Remove> = read(json!([{"id": "a"}]), "/ops").unwrap();
        assert_eq!(one.0.id, "a");
    }

    #[test]
    fn the_schemas_name_the_shapes() {
        let s = schemars::generate::SchemaSettings::draft2020_12()
            .into_generator()
            .into_root_schema_for::<Ops<Op>>()
            .to_value();
        let text = s.to_string();
        assert!(
            text.contains("\"const\":\"add\"") || text.contains("\"enum\":[\"add\"]"),
            "{text}"
        );
        assert!(text.contains("nanometres"), "{text}");
    }
}
