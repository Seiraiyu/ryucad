//! The ops `footprint create --ops` and `footprint edit --ops` take,
//! typed (ryueda 15.C, design 1366 phase 7): each op read as its verb's
//! and object's fields, a fault pointing at the field at fault
//! (`/ops/0/drill/shape`) with what was wanted. Each serializes to
//! exactly the JSON it read, which [`super::apply`] applies as before;
//! IDs, indexes, geometry and the footprint's own checks are judged
//! there still.

use crate::footprint::{Keep, PadKind, PadProperty, RyucadModel, Unused, ZoneConnect};
use crate::input::{self, Angle, Length, Nullable, given};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// A point `[x, y]`: two lengths.
pub type Point = [Length; 2];

/// The pad shapes with no fields of their own, which a bare name gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PadShapeName {
    Circle,
    Rect,
    Oval,
}

/// A pad's shape: a name (`"rect"`), or the file's own object
/// (`{"type": "roundrect", "ratio_ppm": 250000}`) for a shape with fields.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ShapeArg {
    Name(PadShapeName),
    /// Read as a footprint's pad shape, kept as given (no defaults
    /// written), so `apply` sees what was sent.
    Object(#[schemars(with = "crate::footprint::PadShape")] Value),
}

impl<'de> Deserialize<'de> for ShapeArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) => serde_json::from_value(Value::String(s))
                .map(ShapeArg::Name)
                .map_err(D::Error::custom),
            v => {
                crate::footprint::PadShape::deserialize(&v).map_err(D::Error::custom)?;
                Ok(ShapeArg::Object(v))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrillShape {
    Round,
    Slot,
}

/// A pad's drill, replacing its drill whole: `round` by its `diameter`,
/// or a `slot` by its `size`, `offset` from the pad's centre.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrillOp {
    pub shape: DrillShape,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub diameter: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub size: Nullable<[Length; 2]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub offset: Nullable<Point>,
}

/// A pad's thermal relief: its spokes' width, the gap, their angle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThermalOp {
    pub spoke: Length,
    pub gap: Length,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub angle: Nullable<Angle>,
}

/// A through pad's copper on one layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayerPadOp {
    pub shape: ShapeArg,
    pub size: [Length; 2],
}

/// A through pad's stack (ryueda 22.B), replacing its stack whole: every
/// inner layer, the bottom, or named copper layers (`in1`, `bottom`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StackOp {
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub inner: Nullable<LayerPadOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub bottom: Nullable<LayerPadOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub layers: Nullable<BTreeMap<String, LayerPadOp>>,
}

/// `add` a pad: its new ID (`null` for the next free `p<n>`) and its
/// fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddPad {
    pub pad: Option<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub number: Nullable<String>,
    pub kind: PadKind,
    pub shape: ShapeArg,
    pub at: Point,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
    pub size: [Length; 2],
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub drill: Nullable<DrillOp>,
    pub layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub mask_margin: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub paste_margin: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub paste_ratio_ppm: Nullable<i64>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub clearance: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub zone_connect: Nullable<ZoneConnect>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub thermal: Nullable<ThermalOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub property: Nullable<PadProperty>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub die_length: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub stack: Nullable<StackOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub unused: Nullable<Unused>,
}

/// `set` a pad's fields (not `at`: move it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetPad {
    pub pad: String,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub number: Nullable<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub kind: Nullable<PadKind>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub shape: Nullable<ShapeArg>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub size: Nullable<[Length; 2]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub drill: Nullable<DrillOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub layers: Nullable<Vec<String>>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub mask_margin: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub paste_margin: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub paste_ratio_ppm: Nullable<i64>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub clearance: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub zone_connect: Nullable<ZoneConnect>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub thermal: Nullable<ThermalOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub property: Nullable<PadProperty>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub die_length: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub stack: Nullable<StackOp>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub unused: Nullable<Unused>,
}

/// `move` a pad to `at`, or `by` `[dx, dy]` (one of them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MovePad {
    pub pad: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Point")]
    pub at: Option<Point>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Point")]
    pub by: Option<Point>,
}

/// `remove` a pad.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemovePad {
    pub pad: String,
}

/// What a graphic draws (its file's `type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphicType {
    Line,
    Rect,
    Arc,
    Circle,
    Polygon,
    Bezier,
    Text,
}

/// `add` a graphic: its new ID (`null` for the next free `g<n>`), its
/// layer and type, and the fields its type takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddGraphic {
    pub graphic: Option<String>,
    pub layer: String,
    #[serde(rename = "type")]
    pub kind: GraphicType,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub start: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub mid: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub end: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub center: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub points: Nullable<Vec<Point>>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub width: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub radius: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub fill: Nullable<bool>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub text: Nullable<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub at: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub size: Nullable<[Length; 2]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub thickness: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub hidden: Nullable<bool>,
}

/// `set` a graphic's fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetGraphic {
    pub graphic: String,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub layer: Nullable<String>,
    #[serde(default, rename = "type", skip_serializing_if = "Nullable::is_absent")]
    pub kind: Nullable<GraphicType>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub start: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub mid: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub end: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub center: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub points: Nullable<Vec<Point>>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub width: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub radius: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub fill: Nullable<bool>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub text: Nullable<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub at: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub size: Nullable<[Length; 2]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub thickness: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub hidden: Nullable<bool>,
}

/// `move` a graphic `by` `[dx, dy]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveGraphic {
    pub graphic: String,
    pub by: Point,
}

/// `remove` a graphic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveGraphic {
    pub graphic: String,
}

/// `add` a keepout: its new ID (`null` for the next free `k<n>`), its
/// outline, what it keeps out and on which layers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddKeepout {
    pub keepout: Option<String>,
    pub polygon: Vec<Point>,
    pub keeps: Vec<Keep>,
    pub layers: Vec<String>,
    /// An access keepout's height (ryueda 16.E): parts taller are kept out.
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub max_height: Nullable<Length>,
}

/// `set` a keepout's fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetKeepout {
    pub keepout: String,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub polygon: Nullable<Vec<Point>>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub keeps: Nullable<Vec<Keep>>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub layers: Nullable<Vec<String>>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub max_height: Nullable<Length>,
}

/// `move` a keepout `by` `[dx, dy]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveKeepout {
    pub keepout: String,
    pub by: Point,
}

/// `remove` a keepout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveKeepout {
    pub keepout: String,
}

/// The field an op names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldName {
    Reference,
    Value,
}

/// `add` the reference or value field: where it is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddField {
    pub field: FieldName,
    pub layer: String,
    pub at: Point,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
    pub size: [Length; 2],
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub thickness: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub hidden: Nullable<bool>,
}

/// `set` a field's place and size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetField {
    pub field: FieldName,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub layer: Nullable<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub at: Nullable<Point>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub size: Nullable<[Length; 2]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub thickness: Nullable<Length>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub hidden: Nullable<bool>,
}

/// `move` a field to `at`, or `by` `[dx, dy]` (one of them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveField {
    pub field: FieldName,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Point")]
    pub at: Option<Point>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Point")]
    pub by: Option<Point>,
}

/// `remove` a field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveField {
    pub field: FieldName,
}

/// A new model's index: always `null`, the model going last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Last;

impl Serialize for Last {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_none()
    }
}

impl<'de> Deserialize<'de> for Last {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Null => Ok(Last),
            _ => Err(D::Error::custom(
                "a new model's index is null: it goes last",
            )),
        }
    }
}

impl JsonSchema for Last {
    fn schema_name() -> Cow<'static, str> {
        "Last".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A new model's index: null, the model going last.",
            "type": "null"
        })
    }
}

/// `add` a model: a STEP file in the project (`path`) or a ryucad part
/// (`ryucad`), and where it sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddModel {
    pub model: Last,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub path: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "RyucadModel")]
    pub ryucad: Option<RyucadModel>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub offset: Nullable<[Length; 3]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<[Angle; 3]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub scale_ppm: Nullable<[i64; 3]>,
}

/// `set` a model, by its index: its file, offset, rotation, scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetModel {
    pub model: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub offset: Nullable<[Length; 3]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<[Angle; 3]>,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub scale_ppm: Nullable<[i64; 3]>,
}

/// `remove` a model, by its index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveModel {
    pub model: u64,
}

/// `set` an assembly correction (ryueda 23.F, #1608), by its form's
/// name (`jlc`): a quarter turn, null to drop it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAssembly {
    pub assembly: String,
    #[serde(default, skip_serializing_if = "Nullable::is_absent")]
    pub rotation: Nullable<Angle>,
}

/// `remove` an assembly correction, by its form's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveAssembly {
    pub assembly: String,
}

/// One op of a footprint batch: a verb (`op`) on one pad, graphic,
/// keepout, field, model or assembly correction, named by its key.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "op")]
#[allow(clippy::large_enum_variant)]
pub enum FootprintOp {
    #[serde(rename = "add")]
    AddPad(AddPad),
    #[serde(rename = "set")]
    SetPad(SetPad),
    #[serde(rename = "move")]
    MovePad(MovePad),
    #[serde(rename = "remove")]
    RemovePad(RemovePad),
    #[serde(rename = "add")]
    AddGraphic(AddGraphic),
    #[serde(rename = "set")]
    SetGraphic(SetGraphic),
    #[serde(rename = "move")]
    MoveGraphic(MoveGraphic),
    #[serde(rename = "remove")]
    RemoveGraphic(RemoveGraphic),
    #[serde(rename = "add")]
    AddKeepout(AddKeepout),
    #[serde(rename = "set")]
    SetKeepout(SetKeepout),
    #[serde(rename = "move")]
    MoveKeepout(MoveKeepout),
    #[serde(rename = "remove")]
    RemoveKeepout(RemoveKeepout),
    #[serde(rename = "add")]
    AddField(AddField),
    #[serde(rename = "set")]
    SetField(SetField),
    #[serde(rename = "move")]
    MoveField(MoveField),
    #[serde(rename = "remove")]
    RemoveField(RemoveField),
    #[serde(rename = "add")]
    AddModel(AddModel),
    #[serde(rename = "set")]
    SetModel(SetModel),
    #[serde(rename = "remove")]
    RemoveModel(RemoveModel),
    #[serde(rename = "set")]
    SetAssembly(SetAssembly),
    #[serde(rename = "remove")]
    RemoveAssembly(RemoveAssembly),
}

/// The objects an op names, one per op.
const OBJECTS: [&str; 6] = ["pad", "graphic", "keepout", "field", "model", "assembly"];

/// The verbs, as `apply` names them.
const VERBS: &[&str] = &["add", "remove", "set", "move"];

/// An op's fields read as a `T` with their path kept for the fault.
fn fields<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    body: Value,
    variant: fn(T) -> FootprintOp,
) -> Result<FootprintOp, D::Error> {
    input::nested(body).map(variant).map_err(D::Error::custom)
}

impl<'de> Deserialize<'de> for FootprintOp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut m = Map::<String, Value>::deserialize(d)?;
        // The object first, then the verb: `apply`'s order and pointers.
        let named: Vec<&str> = OBJECTS.into_iter().filter(|k| m.contains_key(*k)).collect();
        let [object] = named.as_slice() else {
            return Err(D::Error::custom(
                "an op names one pad, graphic, keepout, field, model or assembly",
            ));
        };
        let verb = match m.remove("op") {
            Some(Value::String(s)) => s,
            Some(_) => {
                input::at_op();
                return Err(D::Error::custom(
                    "invalid type: op, expected add, remove, set or move",
                ));
            }
            None => return Err(D::Error::missing_field("op")),
        };
        let body = Value::Object(m);
        match (verb.as_str(), *object) {
            ("add", "pad") => fields::<D, _>(body, FootprintOp::AddPad),
            ("set", "pad") => fields::<D, _>(body, FootprintOp::SetPad),
            ("move", "pad") => fields::<D, _>(body, FootprintOp::MovePad),
            ("remove", "pad") => fields::<D, _>(body, FootprintOp::RemovePad),
            ("add", "graphic") => fields::<D, _>(body, FootprintOp::AddGraphic),
            ("set", "graphic") => fields::<D, _>(body, FootprintOp::SetGraphic),
            ("move", "graphic") => fields::<D, _>(body, FootprintOp::MoveGraphic),
            ("remove", "graphic") => fields::<D, _>(body, FootprintOp::RemoveGraphic),
            ("add", "keepout") => fields::<D, _>(body, FootprintOp::AddKeepout),
            ("set", "keepout") => fields::<D, _>(body, FootprintOp::SetKeepout),
            ("move", "keepout") => fields::<D, _>(body, FootprintOp::MoveKeepout),
            ("remove", "keepout") => fields::<D, _>(body, FootprintOp::RemoveKeepout),
            ("add", "field") => fields::<D, _>(body, FootprintOp::AddField),
            ("set", "field") => fields::<D, _>(body, FootprintOp::SetField),
            ("move", "field") => fields::<D, _>(body, FootprintOp::MoveField),
            ("remove", "field") => fields::<D, _>(body, FootprintOp::RemoveField),
            ("add", "model") => fields::<D, _>(body, FootprintOp::AddModel),
            ("set", "model") => fields::<D, _>(body, FootprintOp::SetModel),
            ("remove", "model") => fields::<D, _>(body, FootprintOp::RemoveModel),
            ("set", "assembly") => fields::<D, _>(body, FootprintOp::SetAssembly),
            ("remove", "assembly") => fields::<D, _>(body, FootprintOp::RemoveAssembly),
            ("move", "model") => {
                input::at_op();
                Err(D::Error::custom(
                    "a model is placed by set offset, not moved",
                ))
            }
            _ => {
                input::at_op();
                Err(D::Error::unknown_variant(&verb, VERBS))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{Code, Error};
    use crate::input::{self, Ops};
    use serde_json::json;

    /// `ops` read as typed ops and written back: the JSON `apply` sees.
    pub(super) fn round_trip(ops: Value) {
        let read: Ops<FootprintOp> =
            input::read(ops.clone(), "/ops").unwrap_or_else(|e| panic!("{}: {ops}", e.message));
        assert_eq!(serde_json::to_value(&read).unwrap(), ops);
    }

    pub(super) fn fault(ops: Value) -> Error {
        let e = input::read::<Ops<FootprintOp>>(ops, "/ops").unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{}", e.message);
        e
    }

    #[test]
    fn pad_ops_read_and_write_back_as_given() {
        // fpedit's own tests, `tests/cli.rs` and `tests/determinism.rs`.
        round_trip(json!([
            {"op": "add", "pad": null, "number": "1", "kind": "smd",
             "shape": {"type": "roundrect", "ratio_ppm": 250000},
             "at": ["-0.51", 0], "size": ["0.54", "0.64"],
             "layers": ["copper.top", "mask.top", "paste.top"]},
            {"op": "add", "pad": "ep", "number": "3", "kind": "through", "shape": "circle",
             "at": [0, "2 mm"], "size": ["1.7", "1.7"], "rotation": "90 deg",
             "drill": {"shape": "round", "diameter": "1"}, "layers": ["copper.all"],
             "thermal": {"spoke": "0.3", "gap": "0.25"}, "mask_margin": "0.05"},
            {"op": "add", "pad": "s", "number": null, "kind": "npth", "shape": "oval",
             "at": [0, 0], "size": [1000, 2000],
             "drill": {"shape": "slot", "size": ["0.6", "1.2"], "offset": [0, "0.1"], "diameter": null},
             "layers": [], "paste_margin": -5000, "paste_ratio_ppm": -100000,
             "clearance": "0.2 mm", "zone_connect": "thermal_through",
             "thermal": {"spoke": 300000, "gap": 250000, "angle": "45 deg"},
             "property": "heatsink", "die_length": "1.5 mm", "unused": "remove"},
            {"op": "add", "pad": "p1", "number": "1", "kind": "smd", "shape": "rect",
             "at": [1, -1], "size": [1000, 1000], "layers": ["copper.top"]},
            {"op": "set", "pad": "p1", "number": "2", "size": ["0.6", "0.64"]},
            {"op": "set", "pad": "p1", "size": ["1.2mm", "1.2mm"]},
            {"op": "set", "pad": "ep", "thermal": null, "number": null},
            {"op": "set", "pad": "j",
             "stack": {"inner": {"shape": "circle", "size": ["1.2", "1.2"]},
                       "layers": {"bottom": {"shape": "rect", "size": ["1.8", "1.8"]}}},
             "unused": "remove"},
            {"op": "set", "pad": "j", "stack": null, "unused": null},
            {"op": "set", "pad": "p1", "stack": {"inner": {"shape": "circle", "size": ["1.2", "1.2"]}},
             "unused": "remove_keep_ends"},
            {"op": "set", "pad": "p1", "stack": {"bottom": null}},
            // An object shape is kept as given: no `round_ratio_ppm` written.
            {"op": "set", "pad": "p1",
             "shape": {"type": "chamfered", "ratio_ppm": 200000, "corners": ["top_left"]}},
            {"op": "move", "pad": "p1", "by": ["0.01", 0]},
            {"op": "move", "pad": "ep", "at": [0, "2.5"]},
            {"op": "move", "pad": "p1", "by": [i64::MAX, 0]},
            {"op": "move", "pad": "p1", "by": [0, i64::MIN]},
            {"op": "remove", "pad": "ep"}
        ]));
    }

    #[test]
    fn a_pad_fault_points_at_its_field() {
        // #1574: a drill without its shape says so, there.
        let e = fault(
            json!([{"op": "add", "pad": null, "number": "1", "kind": "npth",
            "shape": "circle", "at": [0, 0], "size": ["3", "3"],
            "drill": {"diameter": "3"}, "layers": ["copper.all"]}]),
        );
        assert_eq!(e.details["pointer"], "/ops/0/drill/shape");
        assert_eq!(e.details["wanted"], "the field");
        let e = fault(json!([{"op": "set", "pad": "p1", "kind": "smt"}]));
        assert_eq!(e.details["pointer"], "/ops/0/kind");
        assert_eq!(
            e.details["known"],
            json!(["smd", "through", "connector", "npth"])
        );
        let e = fault(json!([{"op": "set", "pad": "p1", "at": [0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/at");
        let known = e.details["known"].as_array().unwrap();
        assert!(
            known.contains(&json!("size")) && !known.contains(&json!("at")),
            "{known:?}"
        );
        let e = fault(json!([{"op": "set", "pad": "j", "stack": {"middle": {}}}]));
        assert_eq!(e.details["pointer"], "/ops/0/stack/middle");
        assert_eq!(e.details["known"], json!(["inner", "bottom", "layers"]));
        let e = fault(
            json!([{"op": "add", "pad": null, "kind": "smd", "shape": "roundrect",
            "at": [0, 0], "size": [1, 1], "layers": []}]),
        );
        assert_eq!(e.details["pointer"], "/ops/0/shape");
        assert_eq!(e.details["known"], json!(["circle", "rect", "oval"]));
        let e = fault(json!([{"op": "set", "pad": "p1", "size": [1.5, 1]}]));
        assert_eq!(e.details["pointer"], "/ops/0/size/0");
        assert_eq!(
            e.details["wanted"],
            "whole nanometres or a quantity such as \"0.5 mm\""
        );
        let e = fault(json!([{"op": "move", "pad": "p1", "at": null, "by": [0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/at");
        // The walker's own pointers for the op's frame.
        assert_eq!(fault(json!([{"op": "add"}])).details["pointer"], "/ops/0");
        assert_eq!(
            fault(json!([{"op": "remove", "pad": "p1", "graphic": "g1"}])).details["pointer"],
            "/ops/0"
        );
        assert_eq!(
            fault(json!([{"pad": "p1"}])).details["pointer"],
            "/ops/0/op"
        );
        let e = fault(json!([{"op": "remove", "pad": "p1"}, {"op": "explode", "pad": "p1"}]));
        assert_eq!(e.details["pointer"], "/ops/1/op");
        assert_eq!(e.details["known"], json!(["add", "remove", "set", "move"]));
    }

    #[test]
    fn the_schema_names_pad_kinds_and_drills() {
        let text = schemars::schema_for!(Ops<FootprintOp>)
            .to_value()
            .to_string();
        for word in [
            "npth",
            "connector",
            "thermal_through",
            "remove_keep_ends",
            "slot",
            "roundrect",
        ] {
            assert!(text.contains(word), "{word}: {text}");
        }
    }

    #[test]
    fn graphic_and_keepout_ops_read_and_write_back_as_given() {
        // fpedit's and fplint's tests, `PAD_FP` in `tests/cli.rs`.
        round_trip(json!([
            {"op": "add", "graphic": null, "layer": "courtyard.top", "type": "rect",
             "start": ["-0.93", "0.47"], "end": ["0.93", "-0.47"], "width": "0.05"},
            {"op": "add", "graphic": "label", "layer": "fab.top", "type": "text",
             "text": "${REFERENCE}", "at": [0, 0], "size": ["0.26", "0.26"], "thickness": "0.04"},
            {"op": "add", "graphic": "g1", "type": "line", "layer": "silk.top",
             "start": [1, -1], "end": [2, -1], "width": 100},
            {"op": "add", "graphic": null, "type": "arc", "layer": "courtyard.top",
             "start": [0, 0], "mid": ["1", "1"], "end": ["2", 0], "width": "0.05"},
            {"op": "add", "graphic": null, "type": "circle", "layer": "silk.top",
             "center": [0, 0], "radius": "1", "width": "0.1", "fill": true},
            {"op": "add", "graphic": null, "type": "polygon", "layer": "fab.top",
             "points": [[0, 0], ["1", 0], ["1", "1"]], "width": 0, "fill": false},
            {"op": "add", "graphic": null, "type": "bezier", "layer": "fab.top",
             "points": [[0, 0], [1, 1], [2, 1], [3, 0]], "width": "0.1"},
            {"op": "add", "graphic": null, "type": "text", "layer": "fab.top", "text": "x",
             "at": [0, 0], "rotation": "90 deg", "size": [1000, 1000], "hidden": true},
            {"op": "set", "graphic": "g1", "width": "0.1"},
            {"op": "set", "graphic": "g1", "fill": null, "type": "rect"},
            {"op": "move", "graphic": "g1", "by": ["0.07", 0]},
            {"op": "remove", "graphic": "label"},
            {"op": "add", "keepout": null, "polygon": [[0, 0], ["1", 0], ["1", "1"]],
             "keeps": ["tracks", "vias"], "layers": ["copper.top"]},
            {"op": "add", "keepout": "k1", "polygon": [[1, -1], [2, -1], [2, 2]],
             "keeps": ["copper", "pads", "pours", "placements", "holes"], "layers": ["copper.top"]},
            {"op": "add", "keepout": "legs", "polygon": [[0, 0], ["1", 0], ["1", "1"]],
             "keeps": ["placements"], "layers": ["copper.bottom"], "max_height": "0mm"},
            {"op": "set", "keepout": "k1", "keeps": ["tracks"], "layers": null},
            {"op": "set", "keepout": "legs", "max_height": "1.5mm"},
            {"op": "set", "keepout": "legs", "max_height": null},
            {"op": "move", "keepout": "k1", "by": [0, "-1"]},
            {"op": "remove", "keepout": "k1"}
        ]));
    }

    #[test]
    fn a_graphic_or_keepout_fault_points_at_its_field() {
        let e = fault(json!([{"op": "set", "graphic": "g1", "type": "blob"}]));
        assert_eq!(e.details["pointer"], "/ops/0/type");
        assert_eq!(
            e.details["known"],
            json!(["line", "rect", "arc", "circle", "polygon", "bezier", "text"])
        );
        let e = fault(json!([{"op": "add", "keepout": null, "polygon": [[0, 0]],
            "keeps": ["trucks"], "layers": []}]));
        assert_eq!(e.details["pointer"], "/ops/0/keeps/0");
        assert_eq!(
            e.details["known"],
            json!([
                "copper",
                "vias",
                "tracks",
                "pads",
                "pours",
                "placements",
                "holes"
            ])
        );
        let e = fault(json!([{"op": "move", "graphic": "g1"}]));
        assert_eq!(e.details["pointer"], "/ops/0/by");
        assert_eq!(e.details["wanted"], "the field");
        let e = fault(json!([{"op": "move", "keepout": "k1", "at": [0, 0], "by": [0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/at");
        assert_eq!(e.details["known"], json!(["keepout", "by"]));
        let e = fault(json!([{"op": "add", "graphic": null, "type": "line", "start": [0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/layer");
    }

    #[test]
    fn field_and_model_ops_read_and_write_back_as_given() {
        round_trip(json!([
            {"op": "add", "field": "reference", "layer": "silk.top", "at": [0, "1.17"],
             "size": ["1", "1"], "thickness": "0.15"},
            {"op": "add", "field": "value", "layer": "fab.top", "at": [0, "-1.17"],
             "size": ["1", "1"], "rotation": "90 deg", "hidden": false},
            {"op": "move", "field": "value", "by": [0, "-0.1"]},
            {"op": "move", "field": "reference", "at": [0, "2"]},
            {"op": "set", "field": "value", "hidden": true},
            {"op": "set", "field": "value", "thickness": null, "at": [0, 0]},
            {"op": "remove", "field": "reference"},
            {"op": "add", "model": null, "path": "library/models/r.step", "rotation": [0, 0, "90 deg"]},
            {"op": "add", "model": null,
             "ryucad": {"project": "../mech", "part": "heatsink", "rev": "label:A"},
             "offset": [0, 0, "1"]},
            {"op": "add", "model": null, "path": "library/models/box_1x2x3.step",
             "scale_ppm": [1000000, 1000000, 2000000]},
            {"op": "set", "model": 0, "offset": [0, 0, "0.1"]},
            {"op": "set", "model": 1, "path": "library/models/r.step", "rotation": null},
            {"op": "remove", "model": 0}
        ]));
        // `PAD_FP` (tests/cli.rs) and the skill's footprint, whole.
        round_trip(json!([
            {"op": "add", "pad": null, "number": "1", "kind": "smd", "shape": "rect",
             "at": [0, 0], "size": ["1", "1"], "layers": ["copper.top", "mask.top"]},
            {"op": "add", "graphic": null, "type": "rect", "layer": "courtyard.top",
             "start": ["-1", "1"], "end": ["1", "-1"], "width": "0.05"},
            {"op": "add", "field": "reference", "layer": "silk.top", "at": [0, "1.5"],
             "size": ["1", "1"], "thickness": "0.15"}
        ]));
    }

    #[test]
    fn a_field_or_model_fault_points_at_its_field() {
        let e = fault(json!([{"op": "set", "field": "colour"}]));
        assert_eq!(e.details["pointer"], "/ops/0/field");
        assert_eq!(e.details["known"], json!(["reference", "value"]));
        let e = fault(json!([{"op": "add", "model": 0, "path": "library/models/r.step"}]));
        assert_eq!(e.details["pointer"], "/ops/0/model");
        assert!(
            e.message.contains("a new model's index is null"),
            "{}",
            e.message
        );
        let e = fault(json!([{"op": "move", "model": 0, "by": [0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/op");
        assert!(e.message.contains("set offset"), "{}", e.message);
        let e = fault(json!([{"op": "add", "model": null, "path": null,
            "ryucad": {"project": "../mech", "part": "p", "rev": "working"}}]));
        assert_eq!(e.details["pointer"], "/ops/0/path");
        let e = fault(json!([{"op": "add", "model": null,
            "ryucad": {"project": "../mech", "part": "p"}}]));
        assert_eq!(e.details["pointer"], "/ops/0/ryucad/rev");
        let e = fault(json!([{"op": "set", "model": -1, "offset": [0, 0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/model");
        let e = fault(json!([{"op": "set", "model": 0, "offset": [0, 0]}]));
        assert_eq!(e.details["pointer"], "/ops/0/offset");
        let e = fault(json!([{"op": "set", "model": 0, "ryucad": {}}]));
        assert_eq!(e.details["pointer"], "/ops/0/ryucad");
    }

    /// The wire reads the same types: a fault points below the params,
    /// and the server applies exactly what was sent.
    #[test]
    fn the_wire_reads_footprint_ops_typed() {
        use crate::proto::Request;
        let e = Request::from_rpc(
            "footprint.edit",
            Some(json!({"footprint": "f", "ops": [{"op": "set", "pad": "p1", "kind": "smt"}]})),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert_eq!(e.details["pointer"], "/ops/0/kind");
        let op = json!({"op": "add", "pad": null, "kind": "smd", "shape": "rect",
            "at": [0, 0], "size": ["1", "1"], "layers": ["copper.top"]});
        let r =
            Request::from_rpc("footprint.create", Some(json!({"name": "F", "ops": op}))).unwrap();
        let Request::FootprintCreate { ops, .. } = r else {
            panic!("footprint.create")
        };
        assert_eq!(input::values(&ops.0), vec![op]);
        // No ops: none written into the activity log's params.
        let r = Request::from_rpc("footprint.create", Some(json!({"name": "F"}))).unwrap();
        assert!(
            serde_json::to_value(&r).unwrap()["params"]
                .get("ops")
                .is_none()
        );
    }
}
