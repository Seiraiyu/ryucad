//! Batch edits of a symbol: `add`, `remove`, `set` and `move` ops on its
//! pins (by number) and graphics (by ID), applied in order, all or
//! nothing, as ryucad's `sketch.edit` applies its ops. Ops take lengths
//! and angles as quantities (`"2.54 mm"`, `"90 deg"`; whole numbers are
//! nanometres and millidegrees) under names without the file's unit
//! suffixes: `at`, `length`, `radius`, `size`, `rotation`.

use crate::coord;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::input::{Angle, Length, given};
use crate::symbol::{Fill, Graphic, Pin, PinShape, PinType, Side, Symbol};
use crate::units::Unit;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

/// A pin's length when an `add` gives none: KiCad's 100 mil.
pub const PIN_LENGTH_NM: i64 = 2_540_000;

/// What a batch did besides changing the symbol.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    /// The graphic IDs `add` ops gave or were given, in order.
    pub added: Vec<Id>,
    /// Pin numbers removed or renumbered: what library components map.
    pub pins_gone: Vec<String>,
}

// Typed ops (ryueda 15.C, design 1366 phase 7): what `symbol create
// --ops` and `symbol edit --ops` take, read before `apply` and written
// back to the very JSON it walks.

/// A point `[x, y]` as an op gives it: two lengths.
pub type OpPoint = [Length; 2];

/// `"op": "add"`. Each op struct holds its own verb, so it writes it
/// back and its schema names the one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum OpAdd {
    #[serde(rename = "add")]
    Add,
}

/// `"op": "remove"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum OpRemove {
    #[serde(rename = "remove")]
    Remove,
}

/// `"op": "set"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum OpSet {
    #[serde(rename = "set")]
    Set,
}

/// `"op": "move"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum OpMove {
    #[serde(rename = "move")]
    Move,
}

/// The type of graphic an `add` draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphicKind {
    Rect,
    Polyline,
    Arc,
    Circle,
    Bezier,
    Text,
}

/// `unit`: a unit's number, or `null` for a pin or graphic common to
/// every unit (`Some(None)`); absent leaves it as it is.
fn unit_or_null<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<u32>>, D::Error> {
    Option::<u32>::deserialize(d).map(Some)
}

/// Another name and type a pin can take, as an op gives it: its `shape`
/// written back only when given (the file's `Alternate` always writes
/// one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpAlternate {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: PinType,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "PinShape")]
    pub shape: Option<PinShape>,
}

/// `{"op": "add", "pin": "3", …}`: a new pin. Its name is `~` and its
/// length KiCad's 100 mil unless given.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinAdd {
    pub op: OpAdd,
    /// Its number, as text (`1`, `A1`, `EP`).
    pub pin: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub ty: PinType,
    /// The unit it belongs to; `null` (or none) for every unit.
    #[serde(
        default,
        deserialize_with = "unit_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u32>")]
    pub unit: Option<Option<u32>>,
    /// The connection point.
    pub at: OpPoint,
    pub side: Side,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Length")]
    pub length: Option<Length>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "PinShape")]
    pub shape: Option<PinShape>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Vec<OpAlternate>")]
    pub alternates: Option<Vec<OpAlternate>>,
}

/// `{"op": "set", "pin": "3", …}`: a pin's fields changed, its number
/// too by `number`; `move` moves it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinSet {
    pub op: OpSet,
    pub pin: String,
    /// Its new number.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub number: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub name: Option<String>,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "PinType")]
    pub ty: Option<PinType>,
    /// The unit it belongs to; `null` makes it common to every unit.
    #[serde(
        default,
        deserialize_with = "unit_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u32>")]
    pub unit: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Side")]
    pub side: Option<Side>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Length")]
    pub length: Option<Length>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "PinShape")]
    pub shape: Option<PinShape>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Vec<OpAlternate>")]
    pub alternates: Option<Vec<OpAlternate>>,
}

/// `{"op": "move", "pin": "3", "at": […]}` or `"by": [dx, dy]`: one of
/// the two (`apply` checks).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinMove {
    pub op: OpMove,
    pub pin: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub at: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub by: Option<OpPoint>,
}

/// `{"op": "remove", "pin": "3"}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinRemove {
    pub op: OpRemove,
    pub pin: String,
}

/// `{"op": "add", "graphic": "rect", …}`: a new graphic, its ID the next
/// `g<n>` unless `id` gives one. Which fields a type needs is checked as
/// the graphic is made (`start`/`end` for a rect, `points` for a
/// polyline or a bezier's four, `start`/`mid`/`end` for an arc,
/// `center`/`radius` for a circle, `text`/`at`/`size` for text).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphicAdd {
    pub op: OpAdd,
    /// The type of graphic.
    pub graphic: GraphicKind,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub id: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub start: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub mid: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub end: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Vec<OpPoint>")]
    pub points: Option<Vec<OpPoint>>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub center: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Length")]
    pub radius: Option<Length>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Fill")]
    pub fill: Option<Fill>,
    /// The unit it belongs to; `null` (or none) for every unit.
    #[serde(
        default,
        deserialize_with = "unit_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u32>")]
    pub unit: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub text: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub at: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Length")]
    pub size: Option<Length>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Angle")]
    pub rotation: Option<Angle>,
}

/// `{"op": "set", "graphic": "g1", …}`: a graphic's fields changed (the
/// ones its type has).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphicSet {
    pub op: OpSet,
    /// Its ID (`g1`).
    pub graphic: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub start: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub mid: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub end: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Vec<OpPoint>")]
    pub points: Option<Vec<OpPoint>>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub center: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Length")]
    pub radius: Option<Length>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Fill")]
    pub fill: Option<Fill>,
    /// The unit it belongs to; `null` makes it common to every unit.
    #[serde(
        default,
        deserialize_with = "unit_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u32>")]
    pub unit: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub text: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpPoint")]
    pub at: Option<OpPoint>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Length")]
    pub size: Option<Length>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Angle")]
    pub rotation: Option<Angle>,
}

/// `{"op": "move", "graphic": "g1", "by": [dx, dy]}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphicMove {
    pub op: OpMove,
    pub graphic: String,
    pub by: OpPoint,
}

/// `{"op": "remove", "graphic": "g1"}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphicRemove {
    pub op: OpRemove,
    pub graphic: String,
}

/// One op of a symbol batch: its verb (`op`) on a pin (by number) or a
/// graphic (by ID, or a type to add). Read as [`apply`] picks it, the
/// pin or graphic first, then the verb; each written back as read.
#[derive(Clone, Debug, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum SymbolOp {
    AddPin(PinAdd),
    SetPin(PinSet),
    MovePin(PinMove),
    RemovePin(PinRemove),
    AddGraphic(GraphicAdd),
    SetGraphic(GraphicSet),
    MoveGraphic(GraphicMove),
    RemoveGraphic(GraphicRemove),
}

impl<'de> Deserialize<'de> for SymbolOp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<SymbolOp, D::Error> {
        use serde::de::Error as _;
        let m = Map::<String, Value>::deserialize(d)?;
        let on_pin = m.contains_key("pin");
        if on_pin == m.contains_key("graphic") {
            return Err(D::Error::custom("an op names a pin or a graphic"));
        }
        let verb = match m.get("op") {
            Some(Value::String(s)) => s.clone(),
            Some(_) => {
                crate::input::at_op();
                return Err(D::Error::custom("invalid type: op, expected an op's name"));
            }
            None => return Err(D::Error::missing_field("op")),
        };
        let v = Value::Object(m);
        use crate::input::nested;
        let read = match (verb.as_str(), on_pin) {
            ("add", true) => nested(v).map(SymbolOp::AddPin),
            ("set", true) => nested(v).map(SymbolOp::SetPin),
            ("move", true) => nested(v).map(SymbolOp::MovePin),
            ("remove", true) => nested(v).map(SymbolOp::RemovePin),
            ("add", false) => nested(v).map(SymbolOp::AddGraphic),
            ("set", false) => nested(v).map(SymbolOp::SetGraphic),
            ("move", false) => nested(v).map(SymbolOp::MoveGraphic),
            ("remove", false) => nested(v).map(SymbolOp::RemoveGraphic),
            (other, _) => {
                crate::input::at_op();
                return Err(D::Error::unknown_variant(
                    other,
                    &["add", "remove", "set", "move"],
                ));
            }
        };
        read.map_err(D::Error::custom)
    }
}

pub(crate) fn op_error(i: usize, field: &str, msg: impl Into<String>) -> Error {
    let ptr = if field.is_empty() {
        format!("/ops/{i}")
    } else {
        format!("/ops/{i}/{field}")
    };
    Error::new(Code::InvalidParam, msg).with("pointer", ptr)
}

/// Refuses fields an op doesn't take.
pub(crate) fn only(o: &Map<String, Value>, i: usize, fields: &[&str]) -> Result<()> {
    match o.keys().find(|k| !fields.contains(&k.as_str())) {
        None => Ok(()),
        Some(k) => {
            let accepts: Vec<&str> = fields.iter().copied().filter(|f| *f != "op").collect();
            Err(op_error(
                i,
                k,
                format!("this op takes no {k} (it takes {})", accepts.join(", ")),
            )
            .with("accepts", accepts))
        }
    }
}

/// The fields a pin op takes as the file has them, quantities converted:
/// `length` becomes `length_nm`, `at` nanometres.
const PIN_FIELDS: [&str; 7] = ["name", "type", "unit", "at", "side", "length", "shape"];

/// The fields a graphic op takes: `radius`, `size` and `rotation` become
/// `radius_nm`, `size_nm` and `rotation_mdeg`.
const GRAPHIC_FIELDS: [&str; 12] = [
    "start", "mid", "end", "points", "center", "radius", "fill", "unit", "text", "at", "size",
    "rotation",
];

/// Writes the op's fields of `names` into `into` as the file has them.
fn file_fields(
    o: &Map<String, Value>,
    i: usize,
    names: &[&str],
    unit: Unit,
    into: &mut Map<String, Value>,
) -> Result<()> {
    let at = |f: &str| {
        let ptr = format!("/ops/{i}/{f}");
        move |e: Error| e.with("pointer", ptr)
    };
    for name in names {
        let Some(v) = o.get(*name) else { continue };
        let (key, value) = match *name {
            "at" | "start" | "mid" | "end" | "center" => {
                (*name, json!(coord::point(v, unit).map_err(at(name))?))
            }
            "points" => {
                let list = v
                    .as_array()
                    .ok_or_else(|| op_error(i, name, "points is a list of [x, y]"))?;
                let points = list
                    .iter()
                    .map(|p| coord::point(p, unit))
                    .collect::<Result<Vec<_>>>()
                    .map_err(at(name))?;
                ("points", json!(points))
            }
            "length" => ("length_nm", json!(coord::nm(v, unit).map_err(at(name))?)),
            "radius" => ("radius_nm", json!(coord::nm(v, unit).map_err(at(name))?)),
            "size" => ("size_nm", json!(coord::nm(v, unit).map_err(at(name))?)),
            "rotation" => ("rotation_mdeg", json!(coord::mdeg(v).map_err(at(name))?)),
            // `"unit": null` makes it common to every unit.
            "unit" if v.is_null() => {
                into.remove("unit");
                continue;
            }
            n => (n, v.clone()),
        };
        into.insert(key.to_owned(), value);
    }
    Ok(())
}

/// `into` read as a `T`, or the op's fault.
pub(crate) fn typed<T: serde::de::DeserializeOwned>(
    into: Map<String, Value>,
    i: usize,
    what: &str,
) -> Result<T> {
    serde_json::from_value(Value::Object(into))
        .map_err(|e| op_error(i, "", format!("not a {what}: {e}")))
}

fn pin_number(o: &Map<String, Value>, i: usize, field: &str) -> Result<String> {
    o.get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| op_error(i, field, format!("{field} is a pin number, as text")))
}

fn graphic_id(o: &Map<String, Value>, i: usize, s: &Symbol) -> Result<Id> {
    let text = o
        .get("graphic")
        .and_then(Value::as_str)
        .ok_or_else(|| op_error(i, "graphic", "graphic is a graphic's ID (g1)"))?;
    let id =
        Id::parse(text, "graphic").map_err(|e| e.with("pointer", format!("/ops/{i}/graphic")))?;
    if !s.graphics.contains_key(&id) {
        return Err(
            Error::new(Code::NotFound, format!("the symbol has no graphic {id}"))
                .with("graphic", &id)
                .with("pointer", format!("/ops/{i}/graphic")),
        );
    }
    Ok(id)
}

fn existing_pin(o: &Map<String, Value>, i: usize, s: &Symbol) -> Result<String> {
    let n = pin_number(o, i, "pin")?;
    if !s.pins.contains_key(&n) {
        return Err(
            Error::new(Code::PinNotFound, format!("the symbol has no pin {n}"))
                .with("pin", &n)
                .with("pointer", format!("/ops/{i}/pin")),
        );
    }
    Ok(n)
}

/// The next free `<prefix><n>` after a map's keys (the largest `n` plus
/// one), or `None` when there is none to form: a key holding `u64::MAX`
/// (7.F's review). Shared by a symbol's graphics and a footprint's pads,
/// graphics and keepouts.
pub(crate) fn next_id<T>(m: &std::collections::BTreeMap<Id, T>, prefix: &str) -> Option<Id> {
    let n = m
        .keys()
        .filter_map(|id| id.as_str().strip_prefix(prefix)?.parse::<u64>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)?;
    Some(Id::parse(&format!("{prefix}{n}"), "generated ID").expect("generated IDs are IDs"))
}

/// The refusal of an add asking for the next free ID when there is none.
pub(crate) fn no_next_id(i: usize, key: &str, prefix: &str) -> Error {
    op_error(
        i,
        key,
        format!(
            "there is no free {prefix}<n> after {prefix}{}; give the new {key} an ID",
            u64::MAX
        ),
    )
    .with("reason", "no_next_id")
}

/// `p` moved by `d`: refused, at the op's `by`, when that leaves the
/// range of coordinates (an overflow before 7.F's review).
pub(crate) fn moved(p: [i64; 2], d: [i64; 2], i: usize) -> Result<[i64; 2]> {
    match (p[0].checked_add(d[0]), p[1].checked_add(d[1])) {
        (Some(x), Some(y)) => Ok([x, y]),
        _ => Err(
            op_error(i, "by", "moving by that leaves the range of coordinates")
                .with("reason", "out_of_range"),
        ),
    }
}
pub(crate) fn offset(o: &Map<String, Value>, i: usize, unit: Unit) -> Result<[i64; 2]> {
    let by = o
        .get("by")
        .ok_or_else(|| op_error(i, "by", "move by [dx, dy]"))?;
    coord::point(by, unit).map_err(|e| e.with("pointer", format!("/ops/{i}/by")))
}

/// Applies a batch of edits to `s`, in order. Lengths typed as bare
/// numbers are in `unit`.
pub fn apply(s: &mut Symbol, ops: &[Value], unit: Unit) -> Result<Applied> {
    let mut applied = Applied::default();
    for (i, op) in ops.iter().enumerate() {
        let o = op
            .as_object()
            .ok_or_else(|| op_error(i, "", "an op is an object such as {\"op\": \"add\", ...}"))?;
        let verb = o.get("op").and_then(Value::as_str);
        let on_pin = o.contains_key("pin");
        if on_pin == o.contains_key("graphic") {
            return Err(op_error(i, "", "an op names a pin or a graphic"));
        }
        match (verb, on_pin) {
            (Some("add"), true) => {
                let mut fields: Vec<&str> = vec!["op", "pin", "alternates"];
                fields.extend(PIN_FIELDS);
                only(o, i, &fields)?;
                let n = pin_number(o, i, "pin")?;
                if s.pins.contains_key(&n) {
                    return Err(Error::new(
                        Code::DuplicateId,
                        format!("the symbol already has pin {n}"),
                    )
                    .with("pin", &n)
                    .with("pointer", format!("/ops/{i}/pin")));
                }
                let mut into = Map::new();
                into.insert("name".into(), json!("~"));
                into.insert("length_nm".into(), json!(PIN_LENGTH_NM));
                file_fields(o, i, &PIN_FIELDS, unit, &mut into)?;
                if let Some(a) = o.get("alternates") {
                    into.insert("alternates".into(), a.clone());
                }
                let pin: Pin = typed(into, i, "pin")?;
                s.pins.insert(n, pin);
            }
            (Some("add"), false) => {
                let mut fields: Vec<&str> = vec!["op", "graphic", "id"];
                fields.extend(GRAPHIC_FIELDS);
                only(o, i, &fields)?;
                let ty = o.get("graphic").and_then(Value::as_str).ok_or_else(|| {
                    op_error(
                        i,
                        "graphic",
                        "add a graphic of a type: rect, polyline, arc, circle, bezier or text",
                    )
                })?;
                let id = match o.get("id") {
                    Some(v) => {
                        let id = v
                            .as_str()
                            .ok_or_else(|| op_error(i, "id", "id is text"))
                            .and_then(|t| {
                                Id::parse(t, "graphic")
                                    .map_err(|e| e.with("pointer", format!("/ops/{i}/id")))
                            })?;
                        if s.graphics.contains_key(&id) {
                            return Err(Error::new(
                                Code::DuplicateId,
                                format!("the symbol already has {id}"),
                            )
                            .with("pointer", format!("/ops/{i}/id")));
                        }
                        id
                    }
                    None => s
                        .next_graphic()
                        .ok_or_else(|| no_next_id(i, "graphic", "g"))?,
                };
                let mut into = Map::new();
                into.insert("type".into(), json!(ty));
                file_fields(o, i, &GRAPHIC_FIELDS, unit, &mut into)?;
                let g: Graphic = typed(into, i, "graphic")?;
                s.graphics.insert(id.clone(), g);
                applied.added.push(id);
            }
            (Some("remove"), true) => {
                only(o, i, &["op", "pin"])?;
                let n = existing_pin(o, i, s)?;
                s.pins.remove(&n);
                applied.pins_gone.push(n);
            }
            (Some("remove"), false) => {
                only(o, i, &["op", "graphic"])?;
                let id = graphic_id(o, i, s)?;
                s.graphics.remove(&id);
            }
            (Some("set"), true) => {
                let mut fields: Vec<&str> = vec!["op", "pin", "number", "alternates"];
                fields.extend(PIN_FIELDS.iter().filter(|f| **f != "at"));
                only(o, i, &fields)?;
                let n = existing_pin(o, i, s)?;
                let mut into = match serde_json::to_value(&s.pins[&n]).expect("pins serialize") {
                    Value::Object(m) => m,
                    _ => unreachable!("a pin is an object"),
                };
                file_fields(o, i, &PIN_FIELDS, unit, &mut into)?;
                if let Some(a) = o.get("alternates") {
                    into.insert("alternates".into(), a.clone());
                }
                let pin: Pin = typed(into, i, "pin")?;
                let to = match o.get("number") {
                    Some(_) => pin_number(o, i, "number")?,
                    None => n.clone(),
                };
                if to != n {
                    if s.pins.contains_key(&to) {
                        return Err(Error::new(
                            Code::DuplicateId,
                            format!("the symbol already has pin {to}"),
                        )
                        .with("pin", &to)
                        .with("pointer", format!("/ops/{i}/number")));
                    }
                    s.pins.remove(&n);
                    applied.pins_gone.push(n);
                }
                s.pins.insert(to, pin);
            }
            (Some("set"), false) => {
                let mut fields: Vec<&str> = vec!["op", "graphic"];
                fields.extend(GRAPHIC_FIELDS);
                only(o, i, &fields)?;
                let id = graphic_id(o, i, s)?;
                let mut into =
                    match serde_json::to_value(&s.graphics[&id]).expect("graphics serialize") {
                        Value::Object(m) => m,
                        _ => unreachable!("a graphic is an object"),
                    };
                file_fields(o, i, &GRAPHIC_FIELDS, unit, &mut into)?;
                let g: Graphic = typed(into, i, "graphic")?;
                s.graphics.insert(id, g);
            }
            (Some("move"), true) => {
                only(o, i, &["op", "pin", "at", "by"])?;
                let n = existing_pin(o, i, s)?;
                let pin = s.pins.get_mut(&n).expect("found");
                match (o.get("at"), o.get("by")) {
                    (Some(at), None) => {
                        pin.at = coord::point(at, unit)
                            .map_err(|e| e.with("pointer", format!("/ops/{i}/at")))?
                    }
                    (None, Some(_)) => {
                        let d = offset(o, i, unit)?;
                        pin.at = moved(pin.at, d, i)?;
                    }
                    _ => return Err(op_error(i, "", "move a pin to at, or by [dx, dy]")),
                }
            }
            (Some("move"), false) => {
                only(o, i, &["op", "graphic", "by"])?;
                let id = graphic_id(o, i, s)?;
                let d = offset(o, i, unit)?;
                for p in s.graphics.get_mut(&id).expect("found").points_mut() {
                    *p = moved(*p, d, i)?;
                }
            }
            _ => return Err(op_error(i, "op", "op is add, remove, set or move")),
        }
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbol::tests::resistor;
    use crate::symbol::{Fill, PinType, Side};

    /// Every symbol op shape the walker takes, from this file's tests, the
    /// CLI's tests and support (`tests/cli.rs` RESISTOR,
    /// `tests/support/draw.rs`), the skills (`ryueda-parts`), symlint's
    /// fixes and `template::add_op`: read typed and written back the same
    /// (ryueda 15.C).
    #[test]
    fn every_symbol_op_shape_reads_and_writes_back() {
        use crate::input::{Ops, read};
        let mut shapes = vec![
            json!({"op": "add", "pin": "3", "name": "SENSE", "type": "input", "at": ["2.54", "0"], "side": "left"}),
            json!({"op": "set", "pin": "3", "number": "S", "shape": "inverted", "length": "100 mil"}),
            json!({"op": "move", "pin": "S", "by": [0, "-1.27 mm"]}),
            json!({"op": "remove", "pin": "S"}),
            json!({"op": "set", "pin": "1", "unit": 1}),
            json!({"op": "set", "pin": "1", "unit": null}),
            json!({"op": "add", "graphic": "circle", "center": [0, 0], "radius": "0.5 mm", "fill": "body"}),
            json!({"op": "add", "graphic": "text", "id": "label", "text": "R", "at": [0, 0], "size": "1.27", "rotation": "90"}),
            json!({"op": "add", "graphic": "polyline", "points": [[0, 0], ["1", "1"]]}),
            json!({"op": "move", "graphic": "g1", "by": ["1 mm", 0]}),
            json!({"op": "set", "graphic": "g2", "radius": 250000}),
            json!({"op": "remove", "graphic": "label"}),
            json!({"op": "move", "pin": "1", "by": [i64::MAX, i64::MAX]}),
            json!({"op": "move", "graphic": "g1", "by": [0, i64::MIN]}),
            json!({"op": "add", "graphic": "rect", "id": format!("g{}", u64::MAX), "start": [0, 0], "end": [10, 10]}),
            json!({"op": "add", "graphic": "arc", "start": [i64::MIN, i64::MIN], "mid": [i64::MAX, 0], "end": [0, i64::MAX]}),
            json!({"op": "add", "graphic": "bezier", "points": [[0, 0], [1, 1], [2, 1], [3, 0]], "unit": null}),
            // tests/cli.rs RESISTOR and the skills' R_Small.
            json!({"op": "add", "pin": "1", "type": "passive", "at": ["0", "3.81"], "side": "up", "length": "1.27 mm"}),
            json!({"op": "add", "graphic": "rect", "start": ["-1.016", "2.54"], "end": ["1.016", "-2.54"]}),
            json!({"op": "add", "pin": "1", "type": "input", "at": [0, 0], "side": "left", "unit": 1}),
            json!({"op": "set", "pin": "1", "name": "A"}),
            json!({"op": "move", "graphic": "g1", "by": ["0.1 mm", 0]}),
            // tests/support/draw.rs.
            json!({"op": "add", "pin": "1", "name": "IN", "type": "input", "at": ["-7.62 mm", "0 mm"], "side": "right", "length": "2.54 mm"}),
            json!({"op": "add", "graphic": "rect", "start": ["-1.016 mm", "2.54 mm"], "end": ["1.016 mm", "-2.54 mm"], "fill": "none"}),
            json!({"op": "add", "graphic": "polyline", "points": [["0 mm", "0 mm"], ["1 mm", "1 mm"]], "fill": "body"}),
            // symlint's fixes.
            json!({"op": "move", "pin": "1", "at": [0, 3_810_000]}),
            json!({"op": "set", "pin": "1", "length": 2_540_000}),
            json!({"op": "set", "pin": "4", "side": "right"}),
            json!({"op": "set", "graphic": "g1", "start": [-1_016_000, 2_540_000], "end": [1_016_000, -2_540_000]}),
            // Alternates, with and without a shape.
            json!({"op": "add", "pin": "5", "type": "bidirectional", "at": [0, 0], "side": "left",
                   "alternates": [{"name": "SDA", "type": "bidirectional"}, {"name": "TX", "type": "output", "shape": "line"}]}),
            json!({"op": "set", "pin": "5", "alternates": []}),
        ];
        shapes.push(crate::template::add_op(&Graphic::Rect {
            start: [0, 0],
            end: [1, 1],
            fill: Fill::Body,
            unit: Some(2),
        }));
        shapes.push(crate::template::add_op(&Graphic::Polyline {
            points: vec![[0, 0], [1, 1]],
            fill: Fill::None,
            unit: None,
        }));
        for v in shapes {
            let ops: Ops<SymbolOp> =
                read(v.clone(), "/ops").unwrap_or_else(|e| panic!("{v}: {e:?}"));
            assert_eq!(serde_json::to_value(&ops).unwrap(), json!([v]), "{v}");
        }
        // A list reads as itself.
        let list = json!([{"op": "remove", "pin": "1"}, {"op": "remove", "graphic": "g1"}]);
        let ops: Ops<SymbolOp> = read(list.clone(), "/ops").unwrap();
        assert_eq!(
            crate::input::values(&ops.0),
            list.as_array().unwrap().clone()
        );
        // `"unit": null` is distinct from no unit.
        let SymbolOp::SetPin(p) =
            &read::<Ops<SymbolOp>>(json!({"op": "set", "pin": "1", "unit": null}), "/ops")
                .unwrap()
                .0[0]
        else {
            panic!("a pin set");
        };
        assert_eq!(p.unit, Some(None));
        let SymbolOp::SetPin(p) = &read::<Ops<SymbolOp>>(json!({"op": "set", "pin": "1"}), "/ops")
            .unwrap()
            .0[0]
        else {
            panic!("a pin set");
        };
        assert_eq!(p.unit, None);
    }

    /// A typed symbol op's fault points at the field, with what was
    /// wanted or the names known (ryueda 15.C).
    #[test]
    fn a_bad_symbol_op_says_where_and_what() {
        use crate::input::{Ops, read};
        let e = |v: Value| read::<Ops<SymbolOp>>(v, "/ops").unwrap_err();
        let f =
            e(json!([{"op": "remove", "pin": "1"}, {"op": "set", "pin": "1", "colour": "red"}]));
        assert_eq!(f.code, Code::InvalidParam);
        assert_eq!(f.details["pointer"], "/ops/1/colour");
        assert_eq!(
            f.details["known"],
            json!([
                "op",
                "pin",
                "number",
                "name",
                "type",
                "unit",
                "side",
                "length",
                "shape",
                "alternates"
            ])
        );
        let f = e(json!([{"op": "add", "pin": "1", "type": "inpt", "at": [0, 0], "side": "up"}]));
        assert_eq!(f.details["pointer"], "/ops/0/type");
        assert!(
            f.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("input")),
            "{f:?}"
        );
        let f = e(json!([{"op": "add", "pin": "1", "at": [0, 0], "side": "up"}]));
        assert_eq!(f.details["pointer"], "/ops/0/type");
        assert_eq!(f.details["wanted"], "the field");
        let f = e(json!([{"op": "add", "graphic": "blob"}]));
        assert_eq!(f.details["pointer"], "/ops/0/graphic");
        assert_eq!(
            f.details["known"],
            json!(["rect", "polyline", "arc", "circle", "bezier", "text"])
        );
        let f = e(json!([{"op": "move", "graphic": "g1", "by": [true, 0]}]));
        assert_eq!(f.details["pointer"], "/ops/0/by/0");
        assert_eq!(
            f.details["wanted"],
            "whole nanometres or a quantity such as \"0.5 mm\""
        );
        let f = e(json!([{"op": "set", "pin": "1", "at": [0, 0]}]));
        assert_eq!(f.details["pointer"], "/ops/0/at");
        let f = e(json!([{"op": "set", "pin": "1", "name": null}]));
        assert_eq!(f.details["pointer"], "/ops/0/name");
        let f = e(
            json!([{"op": "set", "pin": "1", "alternates": [{"name": "TX", "type": "output", "shape": "wavy"}]}]),
        );
        assert_eq!(f.details["pointer"], "/ops/0/alternates/0/shape");
        // The walker's order: a pin or a graphic first, then the verb.
        let f = e(json!([{}]));
        assert_eq!(f.details["pointer"], "/ops/0");
        assert!(
            f.message.contains("an op names a pin or a graphic"),
            "{}",
            f.message
        );
        let f = e(json!([{"op": "remove", "pin": "1", "graphic": "g1"}]));
        assert_eq!(f.details["pointer"], "/ops/0");
        let f = e(json!([{"op": "explode", "pin": "1"}]));
        assert_eq!(f.details["pointer"], "/ops/0/op");
        assert_eq!(f.details["known"], json!(["add", "remove", "set", "move"]));
        let f = e(json!([{"pin": "1"}]));
        assert_eq!(f.details["pointer"], "/ops/0/op");
        let f = e(json!([{"op": 3, "graphic": "g1"}]));
        assert_eq!(f.details["pointer"], "/ops/0/op");
        let f = e(json!([7]));
        assert_eq!(f.details["pointer"], "/ops/0");
    }

    fn ok(s: &mut Symbol, ops: Value) -> Applied {
        apply(s, ops.as_array().unwrap(), Unit::Mm).unwrap()
    }

    fn fails(s: &Symbol, ops: Value) -> Error {
        let mut t = s.clone();
        apply(&mut t, ops.as_array().unwrap(), Unit::Mm).unwrap_err()
    }

    #[test]
    fn pins_are_added_set_renumbered_moved_and_removed() {
        let mut s = resistor();
        ok(
            &mut s,
            json!([
                {"op": "add", "pin": "3", "name": "SENSE", "type": "input", "at": ["2.54", "0"], "side": "left"},
                {"op": "set", "pin": "3", "number": "S", "shape": "inverted", "length": "100 mil"},
                {"op": "move", "pin": "S", "by": [0, "-1.27 mm"]}
            ]),
        );
        let p = &s.pins["S"];
        assert_eq!(
            (p.name.as_str(), p.ty, p.side),
            ("SENSE", PinType::Input, Side::Left)
        );
        assert_eq!((p.at, p.length_nm), ([2_540_000, -1_270_000], 2_540_000));
        assert!(!s.pins.contains_key("3"));
        let a = ok(
            &mut s,
            json!([{"op": "remove", "pin": "S"}, {"op": "set", "pin": "1", "unit": 1}]),
        );
        assert_eq!(a.pins_gone, ["S"]);
        assert_eq!(s.pins["1"].unit, Some(1));
        ok(&mut s, json!([{"op": "set", "pin": "1", "unit": null}]));
        assert_eq!(s.pins["1"].unit, None);
    }

    #[test]
    fn graphics_are_added_with_the_next_id_and_edited() {
        let mut s = resistor();
        let a = ok(
            &mut s,
            json!([
                {"op": "add", "graphic": "circle", "center": [0, 0], "radius": "0.5 mm", "fill": "body"},
                {"op": "add", "graphic": "text", "id": "label", "text": "R", "at": [0, 0], "size": "1.27", "rotation": "90"},
                {"op": "add", "graphic": "polyline", "points": [[0, 0], ["1", "1"]]},
                {"op": "move", "graphic": "g1", "by": ["1 mm", 0]},
                {"op": "set", "graphic": "g2", "radius": 250000}
            ]),
        );
        assert_eq!(
            a.added.iter().map(Id::as_str).collect::<Vec<_>>(),
            ["g2", "label", "g3"]
        );
        assert_eq!(
            s.graphics[&Id::parse("g2", "g").unwrap()],
            Graphic::Circle {
                center: [0, 0],
                radius_nm: 250_000,
                fill: Fill::Body,
                unit: None
            }
        );
        let Graphic::Text {
            rotation_mdeg,
            size_nm,
            ..
        } = &s.graphics[&Id::parse("label", "g").unwrap()]
        else {
            panic!("a text");
        };
        assert_eq!((*rotation_mdeg, *size_nm), (90_000, 1_270_000));
        let Graphic::Rect { start, .. } = &s.graphics[&Id::parse("g1", "g").unwrap()] else {
            panic!("a rect");
        };
        assert_eq!(start[0], -16_000);
        ok(&mut s, json!([{"op": "remove", "graphic": "label"}]));
        assert_eq!(s.graphics.len(), 3);
    }

    #[test]
    fn bad_ops_say_where() {
        let s = resistor();
        let at = |e: Error| {
            (
                e.code,
                e.details["pointer"].as_str().unwrap_or("").to_owned(),
            )
        };
        assert_eq!(
            at(fails(
                &s,
                json!([{"op": "add", "pin": "1", "type": "input", "at": [0, 0], "side": "up"}])
            )),
            (Code::DuplicateId, "/ops/0/pin".into())
        );
        assert_eq!(
            at(fails(&s, json!([{"op": "remove", "pin": "9"}]))),
            (Code::PinNotFound, "/ops/0/pin".into())
        );
        assert_eq!(
            at(fails(&s, json!([{"op": "remove", "graphic": "g9"}]))),
            (Code::NotFound, "/ops/0/graphic".into())
        );
        assert_eq!(
            at(fails(&s, json!([{}, {"op": "explode", "pin": "1"}]))),
            (Code::InvalidParam, "/ops/0".into())
        );
        assert_eq!(
            at(fails(&s, json!([{"op": "explode", "pin": "1"}]))),
            (Code::InvalidParam, "/ops/0/op".into())
        );
        assert_eq!(
            at(fails(
                &s,
                json!([{"op": "set", "pin": "1", "colour": "red"}])
            )),
            (Code::InvalidParam, "/ops/0/colour".into())
        );
        assert_eq!(
            at(fails(&s, json!([{"op": "set", "pin": "1", "at": [0, 0]}]))),
            (Code::InvalidParam, "/ops/0/at".into())
        );
        assert_eq!(
            at(fails(&s, json!([{"op": "add", "graphic": "blob"}]))),
            (Code::InvalidParam, "/ops/0".into())
        );
        assert_eq!(
            at(fails(
                &s,
                json!([{"op": "move", "graphic": "g1", "by": ["1 furlong", 0]}])
            )),
            (Code::InvalidQuantity, "/ops/0/by".into())
        );
        assert_eq!(
            at(fails(&s, json!([{"op": "set", "pin": "1", "number": "2"}]))),
            (Code::DuplicateId, "/ops/0/number".into())
        );
        assert_eq!(
            at(fails(
                &s,
                json!([{"op": "remove", "pin": "1", "graphic": "g1"}])
            )),
            (Code::InvalidParam, "/ops/0".into())
        );
    }

    /// A symbol's pin or graphic moved past the range of coordinates is
    /// refused, not an overflow (7.F's review).
    #[test]
    fn a_move_out_of_range_is_refused() {
        let s = resistor();
        for op in [
            json!({"op": "move", "pin": "1", "by": [i64::MAX, i64::MAX]}),
            json!({"op": "move", "graphic": "g1", "by": [0, i64::MIN]}),
        ] {
            let mut t = s.clone();
            let e = apply(&mut t, &[op], Unit::Mm).unwrap_err();
            assert_eq!(
                (e.code, e.details["reason"].as_str()),
                (Code::InvalidParam, Some("out_of_range"))
            );
            assert_eq!(e.details["pointer"], "/ops/0/by");
        }
    }

    /// Round 2 of 7.F's review: no next graphic ID after
    /// `g18446744073709551615` is refused, never an overflow; and an arc
    /// at the ends of the range is judged without one.
    #[test]
    fn no_next_graphic_id_and_extreme_arcs_are_refused() {
        let mut s = resistor();
        let e = apply(
            &mut s,
            json!([
                {"op": "add", "graphic": "rect", "id": format!("g{}", u64::MAX), "start": [0, 0], "end": [10, 10]},
                {"op": "add", "graphic": "rect", "start": [0, 0], "end": [20, 20]}
            ])
            .as_array()
            .unwrap(),
            Unit::Mm,
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["reason"].as_str()),
            (Code::InvalidParam, Some("no_next_id"))
        );
        assert_eq!(e.details["pointer"], "/ops/1/graphic");
        let mut s = resistor();
        apply(
            &mut s,
            json!([{"op": "add", "graphic": "arc", "start": [i64::MIN, i64::MIN], "mid": [i64::MAX, 0], "end": [0, i64::MAX]}])
                .as_array()
                .unwrap(),
            Unit::Mm,
        )
        .unwrap();
        assert!(s.check().iter().any(|f| f.is_error()));
    }
}
