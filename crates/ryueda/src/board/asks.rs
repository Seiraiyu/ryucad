//! What `board place`, `route`, `pair`, `track add|edit`, `via add` and
//! `hole add` take as JSON, and the board shape flags (contours, and
//! later stackups and keepouts', pours' and drawings' asks) (ryueda 15.C,
//! design 1366 phase 7): typed so a fault names its field. Each type serializes to the JSON it read (less
//! `null`s, which the code that applies them reads as absent), so that
//! code reads what it read before.

use crate::input::{Angle, Length, Ops};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

/// A point: `[x, y]`, lengths (whole nanometres or quantities).
pub type Point = [Length; 2];

/// A point `[x, y]` of two lengths, as the board shape asks name it.
pub type PointAsk = Point;

/// A rectangle `[x0, y0, x1, y1]` of four lengths.
pub type RectAsk = [Length; 4];

/// `ops` as the list `route::asks` reads, as it did before 15.C.
pub fn list<T: Serialize>(ops: Option<Ops<T>>) -> Option<Value> {
    ops.map(|o| Value::Array(crate::input::values(&o.0)))
}

/// Whose board lint preferences `board lint configure` sets (ryueda 16.I).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LintLayer {
    #[default]
    Board,
    Project,
    Org,
}

impl LintLayer {
    pub fn is_board(&self) -> bool {
        *self == LintLayer::Board
    }

    pub fn layer(self) -> crate::board::lint::Layer {
        match self {
            LintLayer::Board => crate::board::lint::Layer::Board,
            LintLayer::Project => crate::board::lint::Layer::Project,
            LintLayer::Org => crate::board::lint::Layer::Org,
        }
    }
}

/// A hole (`board hole add --ops`): unplated, or plated with its ring.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoleAsk {
    pub at: Point,
    pub drill: Length,
    /// Plated, with a ring `pad` wide (#1383).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<Length>,
    /// A plated hole's net (#1383).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// A plated hole's ring where nothing of its net connects (#1382).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unused: Option<crate::footprint::Unused>,
    /// A plated hole's ring under the mask on both sides, not opened
    /// (ryueda 25.B).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tented: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A point, or a reference standing for one: a pad (`R1/1`), a via
/// (`via/<id>`), and where a route takes it a track's end or point
/// (`track/<id>:end`, `track/<id>@X,Y`), a bare `X,Y` or `near:R1/1`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Spot {
    At(Point),
    Ref(String),
}

impl JsonSchema for Spot {
    fn schema_name() -> Cow<'static, str> {
        "Spot".into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let p = g.subschema_for::<Point>();
        json_schema!({
            "description": "A point [x, y], or a reference standing for one (a pad R1/1, a via via/<id>).",
            "anyOf": [p, {"type": "string"}]
        })
    }
}

impl<'de> Deserialize<'de> for Spot {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Spot, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Spot;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a point [x, y] or a reference such as \"R1/1\"")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Spot, E> {
                Ok(Spot::Ref(s.to_owned()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Spot, A::Error> {
                Point::deserialize(de::value::SeqAccessDeserializer::new(seq)).map(Spot::At)
            }
        }
        d.deserialize_any(V)
    }
}

/// A via's per-layer diameters (ryueda 22.B): `LAYER=SIZE` texts, as
/// `--diameter-on` gives them, or an object of layer to size (`null`
/// takes a layer's out), as `route::pairs_of` reads both.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum DiameterOn {
    Pairs(Vec<String>),
    ByLayer(BTreeMap<String, Option<Length>>),
}

impl JsonSchema for DiameterOn {
    fn schema_name() -> Cow<'static, str> {
        "DiameterOn".into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let l = g.subschema_for::<Option<Length>>();
        json_schema!({
            "description": "Diameters on given copper layers: [\"in1=0.45mm\"], or {\"in1\": \"0.45mm\"}.",
            "anyOf": [
                {"type": "array", "items": {"type": "string"}},
                {"type": "object", "additionalProperties": l}
            ]
        })
    }
}

impl<'de> Deserialize<'de> for DiameterOn {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<DiameterOn, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = DiameterOn;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("LAYER=SIZE texts or an object of layer to size")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<DiameterOn, A::Error> {
                Vec::deserialize(de::value::SeqAccessDeserializer::new(seq)).map(DiameterOn::Pairs)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<DiameterOn, A::Error> {
                BTreeMap::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(DiameterOn::ByLayer)
            }
        }
        d.deserialize_any(V)
    }
}

/// A via's copper where nothing of its net connects (ryueda 22.B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unused {
    Keep,
    Remove,
    RemoveKeepEnds,
}

/// A via (`board via add --ops`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ViaAsk {
    pub net: String,
    pub at: Spot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter: Option<Length>,
    /// The first copper layer it joins (top when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The last (bottom when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_on: Option<DiameterOn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unused: Option<Unused>,
    /// One of its net's via styles (ryueda 16.F): its drill, diameter
    /// and span where not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_style: Option<String>,
    /// The layer its barrel still reaches when back-drilled from the
    /// far surface (ryueda 16.F).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrill: Option<String>,
    /// The back-drill's diameter (the drill and 0.2 mm when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrill_drill: Option<Length>,
}

/// A closed contour, or a track's path with arcs: from `start`, each
/// edge a line or an arc through `mid` to its `to`; integers are
/// nanometres, strings lengths (`"10 mm"`, or `"10"` in the project's
/// unit). What `board::cmd::contour_from` reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContourAsk {
    pub start: PointAsk,
    pub edges: Vec<EdgeAsk>,
}

/// One edge of a contour.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EdgeAsk {
    Line(LineTo),
    Arc(ArcTo),
}
crate::tagged_by!(EdgeAsk, "type" { "line" => Line, "arc" => Arc });

/// A straight edge to `to`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineTo {
    pub to: PointAsk,
}

/// An arc from the last point through `mid` to `to`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArcTo {
    pub mid: PointAsk,
    pub to: PointAsk,
}

/// A stackup, top to bottom (`board edit --stackup`): thicknesses are
/// lengths; `er_ppm` is εr and `loss_ppm` the loss tangent in millionths,
/// `er_at_hz` the frequency both were measured at, `roughness_nm` the
/// copper's RMS roughness.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StackupAsk {
    pub layers: Vec<StackLayerAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness_nm: Option<i64>,
    /// The via spans the board may make (ryueda 19.D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spans: Option<Vec<SpanAsk>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<super::stackup::Finish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_colour: Option<super::stackup::Colour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_colour: Option<super::stackup::Colour>,
    /// The finished board's thickness tolerance, millionths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_tolerance_ppm: Option<i64>,
}

/// A via span a stackup allows (ryueda 19.D): its copper layers (`top`,
/// `in1` …, `bottom`), kind, and drill and diameter as lengths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpanAsk {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: super::stackup::SpanKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill_nm: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_nm: Option<Length>,
}

/// `board edit --stackup`: a stackup, or `template:<name>`, a template
/// fitted to the board (ryueda 19.D).
#[derive(Clone, Debug, PartialEq)]
pub enum StackupArg {
    Template(String),
    Stack(StackupAsk),
}

impl Serialize for StackupArg {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            StackupArg::Template(t) => s.serialize_str(t),
            StackupArg::Stack(x) => x.serialize(s),
        }
    }
}

impl JsonSchema for StackupArg {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "StackupArg".into()
    }

    fn json_schema(g: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let stack = g.subschema_for::<StackupAsk>();
        schemars::json_schema!({
            "description": "A stackup, or \"template:<name>\" (`preset stackups` lists them).",
            "anyOf": [stack, {"type": "string", "pattern": "^template:"}]
        })
    }
}

impl<'de> Deserialize<'de> for StackupArg {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<StackupArg, D::Error> {
        use serde::de::{self, MapAccess, Visitor};
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StackupArg;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a stackup object, or \"template:<name>\"")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> std::result::Result<StackupArg, E> {
                if s.starts_with("template:") {
                    Ok(StackupArg::Template(s.to_owned()))
                } else {
                    Err(E::invalid_value(de::Unexpected::Str(s), &self))
                }
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                map: A,
            ) -> std::result::Result<StackupArg, A::Error> {
                StackupAsk::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(StackupArg::Stack)
            }
        }
        d.deserialize_any(V)
    }
}

/// One layer of a stackup.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StackLayerAsk {
    Copper(CopperAsk),
    Dielectric(DielectricAsk),
}
crate::tagged_by!(StackLayerAsk, "kind" { "copper" => Copper, "dielectric" => Dielectric });

/// A copper layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopperAsk {
    pub thickness_nm: Length,
    /// What it carries (ryueda 19.D): signal when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<super::stackup::Role>,
    /// A plane's nets, by board net name (`rail:gnd`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nets: Option<Vec<String>>,
}

/// A dielectric layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DielectricAsk {
    pub thickness_nm: Length,
    /// A core or a prepreg (ryueda 19.D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<super::stackup::Form>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub er_ppm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_ppm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub er_at_hz: Option<i64>,
}

/// The side a height keepout judges parts on; `both` takes it off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeepoutSide {
    Top,
    Bottom,
    Both,
}

/// One keepout (`board keepout add --ops`): a contour or a rectangle, the
/// copper layers it covers (every one when none), what it keeps out, and
/// for a height keepout the tallest part allowed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeepoutAsk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contour: Option<ContourAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<RectAsk>,
    /// `top`, `in1` …, `bottom`, or `all`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<Vec<crate::footprint::Keep>>,
    /// A length (`"2 mm"`), or `none`: a string, as the handler reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<KeepoutSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// One pour (`board pour add --ops`): a net's copper on one layer over
/// the whole board, a rectangle or a contour, with its settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PourAsk {
    /// The net by ID or name (`rail:gnd`).
    pub net: String,
    /// `top`, `in1` …, `bottom`.
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<RectAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contour: Option<ContourAsk>,
    /// Higher pours fill first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<super::pour::Connect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_gap: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_spoke: Option<Length>,
    /// The spokes its connections keep at most and want: 2, 3 or 4
    /// (ryueda 16.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spokes: Option<crate::input::Whole>,
    /// Their turn off the pads' axes, whole degrees: 0 or 45.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoke_angle: Option<crate::input::Whole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub islands: Option<super::pour::Islands>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A board drawing (`board drawing add --ops`): a layer and one shape as
/// a footprint's graphic; points and sizes are lengths, a text's rotation
/// degrees (`rotation`) or millidegrees (`rotation_mdeg`).
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DrawingAsk {
    Line(DrawnLine),
    Rect(DrawnRect),
    Arc(DrawnArc),
    Circle(DrawnCircle),
    Polygon(DrawnPolygon),
    Bezier(DrawnBezier),
    Text(DrawnText),
}
crate::tagged_by!(DrawingAsk, "type" {
    "line" => Line, "rect" => Rect, "arc" => Arc, "circle" => Circle,
    "polygon" => Polygon, "bezier" => Bezier, "text" => Text,
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnLine {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub start: PointAsk,
    pub end: PointAsk,
    pub width_nm: Length,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnRect {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub start: PointAsk,
    pub end: PointAsk,
    pub width_nm: Length,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnArc {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub start: PointAsk,
    pub mid: PointAsk,
    pub end: PointAsk,
    pub width_nm: Length,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnCircle {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub center: PointAsk,
    pub radius_nm: Length,
    pub width_nm: Length,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnPolygon {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub points: Vec<PointAsk>,
    pub width_nm: Length,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnBezier {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub points: [PointAsk; 4],
    pub width_nm: Length,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawnText {
    pub layer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
    pub at: PointAsk,
    /// Degrees (`"90"`, `"90 deg"`) or whole millidegrees; over
    /// `rotation_mdeg` when both are given, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<crate::input::Angle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_mdeg: Option<i64>,
    /// Character width and height.
    pub size_nm: [Length; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_nm: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Reads mirrored (true) or not (false) in the board's frame; absent,
    /// a bottom layer's text reads mirrored (#1814).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<bool>,
    /// The edge the lines of a text of several align to, as it reads;
    /// absent, each is centred (#2191).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify: Option<crate::footprint::Justify>,
}

/// A drawing's shape kind, as `drawing edit` may change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawnKind {
    Line,
    Rect,
    Arc,
    Circle,
    Polygon,
    Bezier,
    Text,
}

/// `board drawing edit --ops`: the keys to change, laid over the
/// drawing's and checked as a whole drawing; `id` is read and dropped,
/// as it was.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingEditAsk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<DrawnKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<PointAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<PointAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid: Option<PointAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<PointAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<PointAsk>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_nm: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_nm: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<PointAsk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<crate::input::Angle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_mdeg: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_nm: Option<[Length; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_nm: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// `left` or `right`; null centres the lines again (#2191).
    #[serde(
        default,
        deserialize_with = "crate::input::nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub justify: Option<Option<crate::footprint::Justify>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A track's path: points (a pad's or via's reference standing for its
/// centre), or a contour with arcs.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Path {
    Points(Vec<Spot>),
    Contour(ContourAsk),
}

impl JsonSchema for Path {
    fn schema_name() -> Cow<'static, str> {
        "Path".into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        let s = g.subschema_for::<Spot>();
        let c = g.subschema_for::<ContourAsk>();
        json_schema!({
            "description": "Two or more points ([x, y] or a pad's or via's reference), or a {start, edges} contour for arcs.",
            "anyOf": [{"type": "array", "items": s}, c]
        })
    }
}

impl<'de> Deserialize<'de> for Path {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Path, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Path;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a list of points or a {start, edges} contour")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Path, A::Error> {
                Vec::deserialize(de::value::SeqAccessDeserializer::new(seq)).map(Path::Points)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Path, A::Error> {
                ContourAsk::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(Path::Contour)
            }
        }
        d.deserialize_any(V)
    }
}

/// A track (`board track add --ops`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackAsk {
    pub net: String,
    pub layer: String,
    /// The rules' width for the net when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    pub path: Path,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// What a track edit changes (`board track edit --ops`): one ask. Its
/// width is text, as the request's `width` is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrackEdit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Path>,
}

/// A part's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Top,
    Bottom,
}

/// A side of the board's outline a part is held against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardEdge {
    Left,
    Right,
    Top,
    Bottom,
    Any,
}

/// A placement constraint: `{near, within}`, `{edge, within}` or `{side}`
/// (`cmd::constraint_of` still judges which, and that `within` is given).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceConstraint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<BoardEdge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Length>,
}

/// A field's place in the part's frame (`cmd::field_of`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FieldPlace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
    /// Degrees as text, millidegrees as an integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Angle>,
    /// Character width and height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Drawn reflected about its own vertical axis, over the footprint's;
    /// null goes back to the footprint's (#1814).
    #[serde(
        default,
        deserialize_with = "crate::input::nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub mirrored: Option<Option<bool>>,
}

/// The designator's and value's places.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<FieldPlace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<FieldPlace>,
}

/// A part placed (`board place --ops`): what `cmd::place` reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceAsk {
    /// An occurrence reference (s1/u1) or a designator.
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
    /// Degrees as text (`"90"`), millidegrees as an integer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<Angle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<BoardEdge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_side: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconstrain: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ungroup: Option<bool>,
    /// The designator's place in the part's frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_at: Option<Point>,
    /// The designator's place in board coordinates (#1488), turned back
    /// into the part's frame; not with `ref_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_at_board: Option<Point>,
    /// Millidegrees as an integer (#1666), degrees as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_rotation: Option<Angle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_hide: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_show: Option<bool>,
    /// The designator drawn mirrored in the part's frame (true), not
    /// (false), or as the footprint says (null) (#1814).
    #[serde(
        default,
        deserialize_with = "crate::input::nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub ref_mirror: Option<Option<bool>>,
    /// Any given replace the part's list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraints: Option<Vec<PlaceConstraint>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Fields>,
}

/// A route's or pair's corners: `45` (the default), `90`, `arc` or `any`
/// (a pair refuses `any`); 45 and 90 as numbers too, as `corners_of`
/// reads them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Corners {
    Number(i64),
    Word(String),
}

const CORNERS: &[&str] = &["45", "90", "arc", "any"];

impl JsonSchema for Corners {
    fn schema_name() -> Cow<'static, str> {
        "Corners".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "45 (the default), 90, arc or any.",
            "anyOf": [{"enum": [45, 90]}, {"enum": ["45", "90", "arc", "any"]}]
        })
    }
}

impl<'de> Deserialize<'de> for Corners {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Corners, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Corners;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("45, 90, \"arc\" or \"any\"")
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> Result<Corners, E> {
                if n == 45 || n == 90 {
                    Ok(Corners::Number(n))
                } else {
                    Err(E::invalid_value(de::Unexpected::Signed(n), &self))
                }
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> Result<Corners, E> {
                match i64::try_from(n) {
                    Ok(i) => self.visit_i64(i),
                    Err(_) => Err(E::invalid_value(de::Unexpected::Unsigned(n), &self)),
                }
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Corners, E> {
                if CORNERS.contains(&s) {
                    Ok(Corners::Word(s.to_owned()))
                } else {
                    Err(E::unknown_variant(s, CORNERS))
                }
            }
        }
        d.deserialize_any(V)
    }
}

/// Along the axis first (`straight`, the default) or diagonal first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Posture {
    Straight,
    Diagonal,
}

/// What other nets' copper in the way does: shoved (the default), walked
/// round, or refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Shove,
    Walkaround,
    Strict,
}

/// Whether a refused route is searched round (`auto`, the default).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Search {
    Auto,
    Off,
}

/// A step of a route or pair: `{through, posture?}` or `{via, to_layer,
/// posture?}` (`routecmd::steps_of` still judges which).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<Point>,
    /// A point, or `near:R1/1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Spot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posture: Option<Posture>,
}

/// A route (`board route --ops`): one ask.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RouteAsk {
    /// Left out, the net its ends are on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// A pad, via, track's end or point, or a point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Spot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Spot>,
    /// `ratsnest:<net>:<n>`, for both ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Step>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posture: Option<Posture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Search>,
    /// 1 to 8: answer that many routes, writing none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidates: Option<u64>,
    /// The via style its vias take (ryueda 16.F), of its net's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_style: Option<String>,
    /// The layers a search may use (ryueda 24.A), plane layers included;
    /// the start's layer and an end's are always searched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_layers: Option<Vec<String>>,
    /// Between ways as short (ryueda 16.I): `tied`, the default, and
    /// `lint` take the one with the fewer lint points, `nearest` refuses
    /// two sides as short and takes the first via place, unasked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefer: Option<crate::board::cmd::Prefer>,
}

/// What a band's lanes end on (ryueda 24.B): their nets' pads (or what
/// `from` and `to` name), or nothing, where the band itself ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LaneEnds {
    Anchors,
    Free,
}

/// A band's lanes left to right: as the nets' ends lie, or as given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LaneOrder {
    Ends,
    Given,
}

/// One lane's net, and what it joins: its one open connection's two ends
/// when left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaneNet {
    pub net: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Spot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Spot>,
}

/// Nets laid as parallel lanes (`board lanes --ops`, ryueda 24.B): one
/// ask.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LanesAsk {
    pub nets: Vec<LaneNet>,
    /// The band's centreline, two waypoints or more.
    pub through: Vec<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<LaneEnds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<LaneOrder>,
    /// Between neighbouring lanes' centres; what the rules need when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<Length>,
    /// The band's; top when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    /// 45 or 90.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posture: Option<Posture>,
    /// What the band does with other nets' copper; entries and exits
    /// never push.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// The layers entries' and exits' searches may use, plane layers
    /// included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_layers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A differential pair (`board pair --ops`): one ask. Its `net` is the
/// command's NET, set by the CLI over any given; `from` and `to` are a
/// part, or a pad per half (`J2/A6,J2/A7`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PairAsk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Top when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Step>>,
    /// 45, 90 or arc (`any` is refused: any-angle legs can't hold a gap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<Corners>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub posture: Option<Posture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The via style its vias take (ryueda 16.F), of its nets'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_style: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::read;
    use serde::de::DeserializeOwned;
    use serde_json::json;

    /// `v` read as a `T` and written back as it was.
    fn same<T: DeserializeOwned + Serialize>(v: Value) {
        let t: T = read(v.clone(), "/ops").unwrap_or_else(|e| panic!("{v}: {}", e.message));
        assert_eq!(serde_json::to_value(&t).unwrap(), v);
    }

    #[test]
    fn hole_asks_read_and_round_trip() {
        same::<Ops<HoleAsk>>(json!([
            {"at": ["5mm", "5mm"], "drill": "3.2mm", "id": "m1"},
            {"at": [1000000, -2000000], "drill": 3200000}
        ]));
        let e = read::<Ops<HoleAsk>>(
            json!([{"at": ["1", "1"], "drill": "1"}, {"at": ["1"], "drill": "1"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1/at");
        let e = read::<Ops<HoleAsk>>(json!([{"at": ["1", "1"], "dril": "1"}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/dril");
        assert_eq!(
            e.details["known"],
            json!([
                "at", "drill", "plated", "pad", "net", "unused", "tented", "id"
            ])
        );
        let e = read::<Ops<HoleAsk>>(json!([{"at": ["1", "1"]}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/drill");
        // The list the code that applies them reads.
        let ops: Ops<HoleAsk> = read(json!({"at": [1, 2], "drill": 3}), "/ops").unwrap();
        assert_eq!(list(Some(ops)), Some(json!([{"at": [1, 2], "drill": 3}])));
    }

    #[test]
    fn via_asks_read_and_round_trip() {
        same::<Ops<ViaAsk>>(json!([
            {"net": "rail:gnd", "at": ["4.85", "2.0"], "id": "g_u2"},
            {"net": "sda", "at": "U1/5", "drill": "0.3mm", "diameter": 600000, "from": "top",
             "to": "in1", "diameter_on": {"in1": "0.45mm", "top": null, "in2": 450000},
             "unused": "remove_keep_ends"},
            {"net": "sda", "at": [1, 2], "diameter_on": ["in1=0.45mm"], "unused": "keep"},
            {"net": "sda", "at": "via/v1", "unused": "remove"}
        ]));
        let e = read::<Ops<ViaAsk>>(
            json!([{"net": "a", "at": [1, 2], "unused": "drop"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/unused");
        assert_eq!(
            e.details["known"],
            json!(["keep", "remove", "remove_keep_ends"])
        );
        let e = read::<Ops<ViaAsk>>(json!([{"net": "a", "at": [1, true]}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/at/1");
        let e = read::<Ops<ViaAsk>>(
            json!([{"net": "a", "at": [1, 2], "diameter_on": {"in1": true}}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/diameter_on/in1");
        let e = read::<Ops<ViaAsk>>(json!([{"net": "a", "at": 5}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/at");
        assert!(
            e.details["wanted"].as_str().unwrap().contains("reference"),
            "{:?}",
            e.details
        );
    }

    #[test]
    fn track_asks_read_and_round_trip() {
        same::<Ops<TrackAsk>>(json!([
            {"id": "vin_loop", "net": "rail:vin", "layer": "top",
             "path": ["U2/1", ["4.1", "2.95"], ["4.1", "1.05"], "U2/3"]},
            {"net": "boot", "layer": "top", "width": "0.25mm", "path": [[1000000, 2000000], "via/g_u2"]},
            {"net": "sda", "layer": "bottom", "width": 250000,
             "path": {"start": ["1", "1"], "edges": [
                 {"type": "line", "to": ["5", "1"]},
                 {"type": "arc", "mid": ["6", "2"], "to": ["7", "1"]}]}}
        ]));
        let e = read::<Ops<TrackAsk>>(
            json!([{"net": "a", "layer": "top", "path": {"start": [0, 0], "edges": [{"type": "curve", "to": [1, 1]}]}}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/path/edges/0/type");
        assert_eq!(e.details["known"], json!(["line", "arc"]));
        let e = read::<Ops<TrackAsk>>(json!([{"net": "a", "layer": "top", "path": 5}]), "/ops")
            .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/path");
        assert!(
            e.details["wanted"].as_str().unwrap().contains("contour"),
            "{:?}",
            e.details
        );
        let e = read::<Ops<TrackAsk>>(
            json!([{"net": "a", "layer": "top", "path": [["1", "x", "2"]]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/path/0");
        let e = read::<Ops<TrackAsk>>(json!([{"net": "a", "path": [[1, 1], [2, 2]]}]), "/ops")
            .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/layer");
    }

    #[test]
    fn a_track_edit_is_one_ask() {
        use crate::input::One;
        same::<One<TrackEdit>>(json!({"path": [["-1", "2"], ["3", "-4"]], "width": "0.3"}));
        same::<One<TrackEdit>>(json!({"net": "sda", "layer": "bottom",
            "path": {"start": [0, 0], "edges": [{"type": "line", "to": [1000000, 0]}]}}));
        same::<One<TrackEdit>>(json!({"path": ["J1/2", ["4.85", "4.23"], "via/g_u2"]}));
        let e = read::<One<TrackEdit>>(json!({"colour": "red"}), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/colour");
        assert_eq!(e.details["known"], json!(["net", "layer", "width", "path"]));
        let e = read::<One<TrackEdit>>(json!([{"width": "0.3"}, {"width": "0.4"}]), "/ops")
            .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
        let one: One<TrackEdit> = read(json!([{"width": "0.3"}]), "/ops").unwrap();
        assert_eq!(one.0.width.as_deref(), Some("0.3"));
        // Its width is text, as the request's is: a bare number is in the
        // project's unit there, so whole nanometres aren't taken.
        let e = read::<One<TrackEdit>>(json!({"width": 300000}), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/width");
    }

    #[test]
    fn place_asks_read_and_round_trip() {
        same::<Ops<PlaceAsk>>(json!([
            {"ref": "R1", "at": ["5", "5"]},
            {"ref": "R2", "at": ["6 mm", "5 mm"], "rotation": "180"},
            {"ref": "J1", "at": ["1.6", "5.5"], "rotation": 180, "side": "bottom"},
            {"ref": "C7", "at": ["14mm", "12.3mm"], "rotation": "0", "constraints": [
                {"near": "U1/1", "within": "3mm"}, {"edge": "left", "within": "0.5mm"}, {"side": "top"}]},
            {"ref": "C1", "fields": {
                "reference": {"at": ["3.2mm", "0.0mm"], "rotation": "270", "size": ["0.8mm", "0.8mm"]},
                "value": {"hidden": true}}},
            {"ref": "R3", "ref_at": [1000, 2000], "ref_rotation": 90000, "ref_hide": true},
            {"ref": "U1", "near": "J1", "within": "2mm", "hold_side": true, "group": "power"},
            {"ref": "U2", "edge": "any", "within": 500000, "unconstrain": false, "ungroup": true, "ref_show": true}
        ]));
        let e = read::<Ops<PlaceAsk>>(
            json!([{"ref": "C7", "constraints": [{"near": "U1/1", "within": "3mm", "far": 1}]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/constraints/0/far");
        assert_eq!(
            e.details["known"],
            json!(["near", "edge", "side", "within"])
        );
        let e = read::<Ops<PlaceAsk>>(json!([{"ref": "R1", "side": "under"}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/side");
        assert_eq!(e.details["known"], json!(["top", "bottom"]));
        let e =
            read::<Ops<PlaceAsk>>(json!([{"ref": "R1"}, {"at": ["1", "1"]}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1/ref");
        let e = read::<Ops<PlaceAsk>>(
            json!([{"ref": "R1", "fields": {"reference": {"at": ["1", "1"], "hidden": "yes"}}}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/fields/reference/hidden");
    }

    #[test]
    fn a_route_is_one_ask() {
        use crate::input::One;
        // A candidate's ops and find-site's, as they answer them.
        same::<One<RouteAsk>>(json!({"net": "buck_en", "connection": "ratsnest:buck_en:0",
            "steps": [{"through": [2900000, 10800000]}, {"via": [45150000, 10600000], "to_layer": "top"}],
            "search": "off"}));
        same::<One<RouteAsk>>(
            json!({"net": "ss", "from": "C4/1", "to": [12000000, 4000000],
            "layer": "top", "steps": [], "mode": "walkaround", "search": "off"}),
        );
        same::<One<RouteAsk>>(
            json!({"from": "U3/24", "to": "30mm,12mm", "layer": "top", "width": "0.15",
            "steps": [{"through": ["30mm", "11mm"], "posture": "diagonal"},
                      {"via": "near:U3/24", "to_layer": "bottom"}],
            "corners": 45, "radius": "1mm", "posture": "straight", "id": "r1", "candidates": 3}),
        );
        same::<One<RouteAsk>>(json!({"corners": "arc"}));
        // A null is absent, as the router reads it.
        let one: One<RouteAsk> = read(json!({"net": "a", "width": null}), "/ops").unwrap();
        assert_eq!(serde_json::to_value(&one).unwrap(), json!({"net": "a"}));
        let e = read::<One<RouteAsk>>(json!({"mode": "fast"}), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/mode");
        assert_eq!(e.details["known"], json!(["shove", "walkaround", "strict"]));
        let e = read::<One<RouteAsk>>(json!({"corners": 60}), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/corners");
        let e = read::<One<RouteAsk>>(json!({"corners": "round"}), "/ops").unwrap_err();
        assert_eq!(e.details["known"], json!(["45", "90", "arc", "any"]));
        let e = read::<One<RouteAsk>>(json!({"steps": [{"through": [1, 2], "via_at": 1}]}), "/ops")
            .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/steps/0/via_at");
        assert_eq!(
            e.details["known"],
            json!(["through", "via", "to_layer", "posture"])
        );
        let e = read::<One<RouteAsk>>(json!([{"net": "a"}, {"net": "b"}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
    }

    #[test]
    fn a_pair_is_one_ask() {
        use crate::input::One;
        same::<One<PairAsk>>(
            json!({"from": "J8/1,J9/1", "to": "J6", "layer": "bottom", "mode": "strict",
            "id": "up", "steps": [{"through": [2900000, 10800000]}, {"via": [45150000, 10600000], "to_layer": "top"}]}),
        );
        same::<One<PairAsk>>(json!({"net": "usb_dp", "from": "C7", "to": "J2/A6,J2/A7",
            "corners": "arc", "radius": "1mm", "posture": "diagonal"}));
        // Route's own fields aren't a pair's.
        let e = read::<One<PairAsk>>(json!({"from": "J8", "width": "0.2"}), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/width");
        let e = read::<One<PairAsk>>(json!([{"from": "J8"}, {"from": "J9"}]), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
    }

    /// Every contour the fixtures and tests send: strings in the project's
    /// unit, quantities, nanometres, arcs, and none of edges (stdin's).
    pub(super) fn contours() -> Vec<serde_json::Value> {
        vec![
            json!({"start":["0","0"],"edges":[{"type":"line","to":["16.5","0"]},{"type":"line","to":["16.5","11"]},{"type":"line","to":["0","11"]},{"type":"line","to":["0","0"]}]}),
            json!({"start":["0mm","0mm"],"edges":[{"type":"line","to":["32mm","0mm"]},{"type":"line","to":["32mm","17mm"]},{"type":"line","to":["0mm","17mm"]},{"type":"line","to":["0mm","0mm"]}]}),
            json!({"start":[0,0],"edges":[{"type":"line","to":[10,10]},{"type":"line","to":[10,0]},{"type":"line","to":[0,10]},{"type":"line","to":[0,0]}]}),
            json!({"start":[0,0],"edges":[{"type":"line","to":["10 mm",0]},{"type":"arc","mid":["12 mm","5 mm"],"to":["10 mm","10 mm"]},{"type":"line","to":[0,0]}]}),
            json!({"start": ["0", "0"], "edges": []}),
        ]
    }

    #[test]
    fn contours_round_trip() {
        for v in contours() {
            let c: ContourAsk = read(v.clone(), "/outline").unwrap();
            assert_eq!(serde_json::to_value(&c).unwrap(), v);
        }
        let list = json!([{"start":["2 mm","2 mm"],"edges":[{"type":"line","to":["4 mm","2 mm"]},{"type":"line","to":["4 mm","4 mm"]},{"type":"line","to":["2 mm","2 mm"]}]}]);
        let c: Vec<ContourAsk> = read(list.clone(), "/cutouts").unwrap();
        assert_eq!(serde_json::to_value(&c).unwrap(), list);
    }

    #[test]
    fn a_contours_fault_points_at_its_field() {
        let e = read::<ContourAsk>(
            json!({"start": [0, 0], "edges": [{"type": "line", "to": [1, 1]}, {"type": "arc", "to": [2, 2]}]}),
            "/outline",
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
        assert_eq!(e.details["pointer"], "/outline/edges/1/mid", "{e:?}");
        assert_eq!(e.details["wanted"], "the field", "{e:?}");
        let e = read::<ContourAsk>(
            json!({"start": [0, 0], "edges": [{"type": "curve", "to": [1, 1]}]}),
            "/outline",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/outline/edges/0/type", "{e:?}");
        assert_eq!(e.details["known"], json!(["line", "arc"]), "{e:?}");
        let e = read::<ContourAsk>(
            json!({"start": [0, 0], "edges": [{"to": [1, 1]}]}),
            "/outline",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/outline/edges/0/type", "{e:?}");
        let e = read::<ContourAsk>(
            json!({"start": [0, 0], "edges": [], "closed": true}),
            "/outline",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/outline/closed", "{e:?}");
        assert_eq!(e.details["known"], json!(["start", "edges"]), "{e:?}");
        let e = read::<ContourAsk>(
            json!({"start": [0, 0], "edges": [{"type": "line", "to": [1.5, 0]}]}),
            "/outline",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/outline/edges/0/to/0", "{e:?}");
        assert_eq!(
            e.details["wanted"], "whole nanometres or a quantity such as \"0.5 mm\"",
            "{e:?}"
        );
        let e = read::<ContourAsk>(json!({"start": [0], "edges": []}), "/outline").unwrap_err();
        assert_eq!(e.details["pointer"], "/outline/start", "{e:?}");
    }

    /// The stackups the tests and skills send.
    pub(super) fn stackups() -> Vec<serde_json::Value> {
        vec![
            json!({"layers":[{"kind":"copper","thickness_nm":"35 um"},{"kind":"dielectric","thickness_nm":"1.53 mm","material":"FR-4","er_ppm":4500000},{"kind":"copper","thickness_nm":35000}]}),
            json!({"layers": [{"kind": "copper", "thickness_nm": 35000},
                {"kind": "dielectric", "thickness_nm": 1530000, "er_ppm": 4300000, "loss_ppm": 20000, "er_at_hz": 1000000000},
                {"kind": "copper", "thickness_nm": 35000}], "roughness_nm": 500}),
            json!({"layers":[{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":200000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":1065000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000},{"kind":"dielectric","thickness_nm":200000,"er_ppm":4400000},{"kind":"copper","thickness_nm":35000}]}),
        ]
    }

    #[test]
    fn stackups_round_trip_and_point_at_their_faults() {
        for v in stackups() {
            let s: StackupAsk = read(v.clone(), "/stackup").unwrap();
            assert_eq!(serde_json::to_value(&s).unwrap(), v);
        }
        let e = read::<StackupAsk>(
            json!({"layers": [{"kind": "copper", "thickness_nm": 35000}, {"kind": "prepreg", "thickness_nm": 1}]}),
            "/stackup",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/stackup/layers/1/kind", "{e:?}");
        assert_eq!(e.details["known"], json!(["copper", "dielectric"]), "{e:?}");
        let e = read::<StackupAsk>(
            json!({"layers": [{"kind": "dielectric", "thickness_nm": 1, "er": 4.4}]}),
            "/stackup",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/stackup/layers/0/er", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("er_ppm")),
            "{e:?}"
        );
        let e = read::<StackupAsk>(json!({"layer": []}), "/stackup").unwrap_err();
        assert_eq!(e.details["pointer"], "/stackup/layer", "{e:?}");
        assert_eq!(
            e.details["known"],
            json!([
                "layers",
                "roughness_nm",
                "spans",
                "finish",
                "mask_colour",
                "silk_colour",
                "thickness_tolerance_ppm"
            ]),
            "{e:?}"
        );
        let e =
            read::<StackupAsk>(json!({"layers": [{"kind": "copper"}]}), "/stackup").unwrap_err();
        assert_eq!(
            e.details["pointer"], "/stackup/layers/0/thickness_nm",
            "{e:?}"
        );
    }

    #[test]
    fn keepout_asks_round_trip_and_point_at_their_faults() {
        let c = contours().remove(3);
        for v in [
            json!([{"rect": [1, 1, 2, 2], "keep": ["vias"], "layer": ["top"]}]),
            json!([{"rect": ["4", "1", "6", "3"], "keep": ["vias", "tracks"], "id": "k1"},
                   {"contour": c, "layer": ["top", "in1"], "keep": ["copper"]},
                   {"rect": [-100, -100, 100, 100], "layer": ["top"], "max_height": "0.5mm", "side": "top", "id": "lid"},
                   {"rect": [0, 0, 1, 1], "keep": ["placements", "holes", "pads", "pours"], "max_height": "none", "side": "both"}]),
        ] {
            let ops: crate::input::Ops<KeepoutAsk> = read(v.clone(), "/ops").unwrap();
            assert_eq!(serde_json::to_value(&ops).unwrap(), v);
        }
        // One ask alone is a list of one.
        let one: crate::input::Ops<KeepoutAsk> =
            read(json!({"rect": [1, 1, 2, 2], "keep": ["vias"]}), "/ops").unwrap();
        assert_eq!(one.0.len(), 1);
        // ryueda 8.D's `layers` for `layer`, now with the keys known.
        let e = read::<crate::input::Ops<KeepoutAsk>>(
            json!([{"rect": [1, 1, 2, 2], "keep": ["vias"], "layers": ["top"]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/layers", "{e:?}");
        assert_eq!(
            e.details["known"],
            json!([
                "contour",
                "rect",
                "layer",
                "keep",
                "max_height",
                "side",
                "id"
            ]),
            "{e:?}"
        );
        let e = read::<crate::input::Ops<KeepoutAsk>>(
            json!([{"rect": [1, 1, 2, 2], "keep": ["via"]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/keep/0", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("vias")),
            "{e:?}"
        );
        let e = read::<crate::input::Ops<KeepoutAsk>>(
            json!([{"rect": [1, 1, 2], "keep": ["vias"]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/rect", "{e:?}");
        let e = read::<crate::input::Ops<KeepoutAsk>>(
            json!([{"contour": {"start": [0, 0], "edges": [{"type": "lin", "to": [1, 0]}]}, "keep": ["vias"]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/contour/edges/0/type", "{e:?}");
        let e = read::<crate::input::Ops<KeepoutAsk>>(
            json!([{"rect": [0, 0, 1, 1], "side": "left"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/side", "{e:?}");
        assert_eq!(
            e.details["known"],
            json!(["top", "bottom", "both"]),
            "{e:?}"
        );
    }

    #[test]
    fn pour_asks_round_trip_and_point_at_their_faults() {
        // The buck's pours (tests/support/buck_board.rs), byte for byte.
        let buck: serde_json::Value = serde_json::from_str("[{\"id\":\"gnd_in1\",\"net\":\"rail:gnd\",\"layer\":\"in1\",\"whole\":true,\"priority\":0},{\"id\":\"gnd_top\",\"net\":\"rail:gnd\",\"layer\":\"top\",\"whole\":true,\"priority\":0},{\"id\":\"v5v_top\",\"net\":\"rail:v5v\",\"layer\":\"top\",\"priority\":2,\"connect\":\"solid\",\"rect\":[\"4.3mm\",\"8.95mm\",\"12.25mm\",\"11.4mm\"]},{\"id\":\"ph_top\",\"net\":\"ph\",\"layer\":\"top\",\"priority\":2,\"connect\":\"solid\",\"contour\":{\"start\":[\"14.3mm\",\"11.7mm\"],\"edges\":[{\"type\":\"line\",\"to\":[\"15.7mm\",\"11.7mm\"]},{\"type\":\"line\",\"to\":[\"14.3mm\",\"11.7mm\"]}]}}]").unwrap();
        for v in [
            buck,
            json!([{"net": "rail:gnd", "layer": "bottom", "whole": true, "clearance": "0.3mm", "min_width": 200000,
                    "thermal_gap": "0.25 mm", "thermal_spoke": "0.3 mm", "islands": "keep", "connect": "thermal", "id": "g"}]),
        ] {
            let ops: crate::input::Ops<PourAsk> = read(v.clone(), "/ops").unwrap();
            assert_eq!(serde_json::to_value(&ops).unwrap(), v);
        }
        let e = read::<crate::input::Ops<PourAsk>>(
            json!([{"net": "gnd", "layer": "top", "whole": true, "connect": "thermals"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/connect", "{e:?}");
        assert_eq!(
            e.details["known"],
            json!(["thermal", "solid", "none"]),
            "{e:?}"
        );
        let e =
            read::<crate::input::Ops<PourAsk>>(json!([{"layer": "top", "whole": true}]), "/ops")
                .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/net", "{e:?}");
        assert_eq!(e.details["wanted"], "the field", "{e:?}");
        let e = read::<crate::input::Ops<PourAsk>>(
            json!([{"net": "gnd", "layer": "top", "whole": true, "cutouts": []}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/cutouts", "{e:?}");
        let e = read::<crate::input::Ops<PourAsk>>(
            json!([{"net": "gnd", "layer": "top", "whole": "yes"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/whole", "{e:?}");
        assert_eq!(e.details["wanted"], "a boolean", "{e:?}");
    }

    #[test]
    fn drawing_asks_round_trip_and_point_at_their_faults() {
        let v = json!([
            {"layer": "silk.top", "type": "line", "start": [1000000, 1000000], "end": [2000000, 1000000], "width_nm": 150000},
            {"layer": "fab.top", "type": "line", "start": ["1mm", "1mm"], "end": ["3mm", "1mm"], "width_nm": 100000, "id": "l"},
            {"layer": "fab.top", "type": "rect", "start": [0, 0], "end": ["2 mm", "1 mm"], "width_nm": "0.1 mm", "fill": true},
            {"layer": "drawings", "type": "arc", "start": [0, 0], "mid": ["1 mm", "1 mm"], "end": ["2 mm", 0], "width_nm": 100000},
            {"layer": "comments", "type": "circle", "center": ["5 mm", "5 mm"], "radius_nm": "1 mm", "width_nm": 0, "fill": false},
            {"layer": "user.7", "type": "polygon", "points": [[0, 0], ["1 mm", 0], ["1 mm", "1 mm"]], "width_nm": 100000, "fill": true},
            {"layer": "eco.1", "type": "bezier", "points": [[0, 0], ["1 mm", "1 mm"], ["2 mm", "1 mm"], ["3 mm", 0]], "width_nm": 100000},
            {"layer": "silk.top", "type": "text", "text": "REV A", "at": ["8", "10"], "rotation": "90", "size_nm": [1000000, 1000000], "thickness_nm": 150000, "id": "rev"},
            {"layer": "silk.bottom", "type": "text", "text": "B", "at": [0, 0], "rotation_mdeg": 0, "size_nm": ["0.8mm", "0.8mm"], "hidden": true},
        ]);
        let ops: crate::input::Ops<DrawingAsk> = read(v.clone(), "/ops").unwrap();
        assert_eq!(serde_json::to_value(&ops).unwrap(), v);
        let e = read::<crate::input::Ops<DrawingAsk>>(
            json!([{"layer": "fab.top", "type": "line", "start": ["1mm", "1mm"], "end": ["3mm", "1mm"]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/width_nm", "{e:?}");
        let e = read::<crate::input::Ops<DrawingAsk>>(
            json!([{"layer": "silk.top", "type": "circel"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/type", "{e:?}");
        assert_eq!(
            e.details["known"],
            json!(["line", "rect", "arc", "circle", "polygon", "bezier", "text"]),
            "{e:?}"
        );
        let e = read::<crate::input::Ops<DrawingAsk>>(
            json!([{"layer": "silk.top", "type": "line", "start": [0, 0], "end": [1, 1], "width_nm": 1, "center": [0, 0]}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/center", "{e:?}");
        assert_eq!(
            e.details["known"],
            json!(["layer", "id", "start", "end", "width_nm"]),
            "{e:?}"
        );
        let e = read::<crate::input::Ops<DrawingAsk>>(
            json!([{"layer": "eco.1", "type": "bezier", "points": [[0, 0], [1, 1]], "width_nm": 1}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/points", "{e:?}");
        // `drawing edit`: one object of keys, or a list of one.
        for v in [
            json!({"text": "REV B"}),
            json!({"start": ["1 mm", "1 mm"], "width_nm": 200000}),
            json!({"type": "circle", "center": [0, 0], "radius_nm": "1 mm"}),
            json!({}),
        ] {
            let one: crate::input::One<DrawingEditAsk> = read(v.clone(), "/ops").unwrap();
            assert_eq!(serde_json::to_value(&one).unwrap(), v);
        }
        let one: crate::input::One<DrawingEditAsk> = read(json!([{"text": "C"}]), "/ops").unwrap();
        assert_eq!(serde_json::to_value(&one).unwrap(), json!({"text": "C"}));
        let e = read::<crate::input::One<DrawingEditAsk>>(
            json!([{"text": "A"}, {"text": "B"}]),
            "/ops",
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1", "{e:?}");
        let e = read::<crate::input::One<DrawingEditAsk>>(json!({"txt": "A"}), "/ops").unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/txt", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("text")),
            "{e:?}"
        );
    }

    /// The property names of `T`'s schema.
    fn properties<T: JsonSchema>() -> std::collections::BTreeSet<String> {
        let v = schemars::schema_for!(T).to_value();
        v["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{v}"))
            .keys()
            .cloned()
            .collect()
    }

    /// Every key a file value serializes, each mapped to the ask field
    /// (or fields) that sets it: a field a later change adds to the file
    /// fails here until the ask takes it (the review of #1947).
    fn every_key_is_asked(
        file: &Value,
        asked: &std::collections::BTreeSet<String>,
        map: &[(&str, &[&str])],
        what: &str,
    ) {
        for k in file.as_object().unwrap().keys() {
            let to: Vec<&str> = match map.iter().find(|(f, _)| f == k) {
                Some((_, to)) => to.to_vec(),
                None => vec![k.as_str()],
            };
            for t in to {
                assert!(
                    asked.contains(t),
                    "{what}: the file's {k} has no ask field {t}: add it to the ask"
                );
            }
        }
    }

    /// A stackup with every field main's file type has, written as the
    /// file writes it, reads back as the ask unchanged (spans, finish,
    /// colours, tolerance, copper roles and nets, dielectric forms).
    #[test]
    fn a_full_stackup_file_reads_as_the_ask() {
        use super::super::file::CopperLayer;
        use super::super::stackup::{
            Colour, Finish, Form, Role, Span, SpanKind, StackLayer, Stackup,
        };
        let file = Stackup {
            layers: vec![
                StackLayer::Copper {
                    thickness_nm: 35_000,
                    role: Role::Mixed,
                    nets: vec!["rail:gnd".into()],
                },
                StackLayer::Dielectric {
                    thickness_nm: 1_500_000,
                    form: Some(Form::Core),
                    material: Some("FR-4".into()),
                    er_ppm: Some(4_500_000),
                    loss_ppm: Some(20_000),
                    er_at_hz: Some(1_000_000_000),
                },
                StackLayer::copper(35_000),
            ],
            roughness_nm: Some(500),
            spans: Some(vec![Span {
                id: "through".into(),
                from: CopperLayer::Top,
                to: CopperLayer::Bottom,
                kind: SpanKind::Through,
                drill_nm: Some(300_000),
                diameter_nm: Some(600_000),
            }]),
            finish: Some(Finish::Enig),
            mask_colour: Some(Colour::Black),
            silk_colour: Some(Colour::White),
            thickness_tolerance_ppm: Some(100_000),
            drawn: Vec::new(),
        };
        let v = serde_json::to_value(&file).unwrap();
        same::<StackupAsk>(v.clone());
        same::<StackupArg>(v);
        same::<StackupArg>(json!("template:jlc-4l"));
    }

    /// A pour with every field set: each of its keys is an ask field
    /// (spokes and spoke_angle among them), and so is every key
    /// `pourcmd` reads from an ask.
    #[test]
    fn every_pour_field_is_asked() {
        use super::super::file::{Contour, CopperLayer};
        use super::super::pour::{Connect, Islands, Pour, ThermalRule};
        let file = Pour {
            net: "gnd".into(),
            layer: CopperLayer::Bottom,
            contour: Some(Contour {
                start: [0, 0],
                edges: Vec::new(),
            }),
            cutouts: vec![Contour {
                start: [0, 0],
                edges: Vec::new(),
            }],
            whole: true,
            priority: 2,
            clearance_nm: Some(200_000),
            min_width_nm: Some(150_000),
            connect: Connect::Solid,
            thermal: Some(ThermalRule {
                gap_nm: 250_000,
                spoke_nm: 300_000,
            }),
            spokes: Some(3),
            spoke_angle: Some(45),
            islands: Islands::Keep,
        };
        let asked = properties::<PourAsk>();
        every_key_is_asked(
            &serde_json::to_value(&file).unwrap(),
            &asked,
            &[
                ("clearance_nm", &["clearance"]),
                ("min_width_nm", &["min_width"]),
                ("thermal", &["thermal_gap", "thermal_spoke"]),
                // `pour edit --cutouts`' alone: no ask makes them.
                ("cutouts", &[]),
            ],
            "pour",
        );
        let walker = include_str!("pourcmd.rs");
        for k in keys_read(walker) {
            assert!(
                k == "cutouts" || asked.contains(&k),
                "pourcmd reads {k}, which PourAsk lacks"
            );
        }
        same::<PourAsk>(
            json!({"net": "gnd", "layer": "top", "whole": true, "spokes": 2, "spoke_angle": "45"}),
        );
    }

    /// A plated hole with every field set: each of its keys is an ask
    /// field (plated, pad, net, unused, tented), and so is every key `hole_add`
    /// reads from an ask.
    #[test]
    fn every_hole_field_is_asked() {
        use super::super::file::{Hole, McadItem};
        let file = Hole {
            at: [1, 2],
            drill_nm: 3_000_000,
            plated: true,
            pad_nm: Some(5_000_000),
            net: Some("gnd".into()),
            unused: crate::footprint::Unused::Remove,
            tented: true,
            mcad: Some(McadItem { item: "h1".into() }),
        };
        let asked = properties::<HoleAsk>();
        every_key_is_asked(
            &serde_json::to_value(&file).unwrap(),
            &asked,
            &[
                ("drill_nm", &["drill"]),
                ("pad_nm", &["pad"]),
                // An envelope's holes alone carry it (ryueda 9.C).
                ("mcad", &[]),
            ],
            "hole",
        );
        let route = include_str!("route.rs");
        let start = route.find("pub fn hole_add(").unwrap();
        let end = start + route[start..].find("\n}\n").unwrap();
        for k in keys_read(&route[start..end]) {
            assert!(
                asked.contains(&k),
                "hole_add reads {k}, which HoleAsk lacks"
            );
        }
        same::<HoleAsk>(
            json!({"at": ["1", "1"], "drill": "1", "plated": true, "pad": "2", "net": "gnd", "unused": "remove", "tented": true}),
        );
    }

    /// The keys `field(a, "…")` and `parsed::<…>(a, "…", …)` read.
    fn keys_read(src: &str) -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        for (i, _) in src.match_indices("(a, \"") {
            let rest = &src[i + 5..];
            if let Some(end) = rest.find('"') {
                out.insert(rest[..end].to_owned());
            }
        }
        out
    }
}
