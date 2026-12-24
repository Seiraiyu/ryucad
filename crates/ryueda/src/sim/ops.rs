//! Testbench ops typed (ryueda 15.C, design 1366 phase 7): what `sim
//! create --ops` and `sim edit --ops` hold, and `sim.create`'s and
//! `sim.edit`'s `ops`. Each op reads exactly what [`super::edit::apply`]
//! takes and serializes back to the JSON it read, so `apply` is
//! unchanged. The member an op names is the first of `measure`, `probe`,
//! `analysis`, `load`, `source`, `model`, `node` it has
//! (`edit::COLLECTIONS`).
//! `null` removes an optional field, and is kept as `null`. It is
//! refused where the testbench needs the field. Values stay text in
//! their units (`"3.3 V"`, `"4k7"`). Limits, bands, phases and fractions
//! are numbers as given ([`Number`]), so `90` stays `90`.

use super::bench::{AnalysisKind, Edge, LoadKind, SourceKind, Wave, What};
use super::edit::COLLECTIONS;
use crate::input::{at_op, given, nested, nullable};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Number, Value, json};
use std::borrow::Cow;
use std::fmt;

/// A measure's limits as an op gives them (`bench::Limits`): numbers in
/// the measure's unit, either absent, `null` as absent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpLimits {
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<f64>")]
    pub min: Option<Option<Number>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<f64>")]
    pub max: Option<Option<Number>>,
}

/// A run's caps as an op gives them (`bench::Caps`): positive integers,
/// each absent cap the engine's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpCaps {
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u64>")]
    pub time_points: Option<Option<u64>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u64>")]
    pub freq_points: Option<Option<u64>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u64>")]
    pub sweep_points: Option<Option<u64>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u64>")]
    pub elements: Option<Option<u64>>,
}

/// A rise or fall time's threshold as an op gives it
/// (`bench::Threshold`): a bare number, a fraction of the window's
/// range, or a level with its unit (`"0.99 V"`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum OpThreshold {
    Fraction(Number),
    Level(String),
}

impl JsonSchema for OpThreshold {
    fn schema_name() -> Cow<'static, str> {
        "SimThreshold".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A rise_time's or fall_time's threshold: a bare number is a fraction of the window's range (0.1 and 0.9 when absent); text with a unit is a level, absolute (\"0.99 V\"). A measure's low and high are both of one form.",
            "type": ["number", "string"],
            "examples": [0.3, "0.99 V"]
        })
    }
}

impl<'de> Deserialize<'de> for OpThreshold {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<OpThreshold, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = OpThreshold;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a fraction (a bare number) or a level with its unit (\"0.99 V\")")
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> std::result::Result<OpThreshold, E> {
                Ok(OpThreshold::Fraction(n.into()))
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> std::result::Result<OpThreshold, E> {
                Ok(OpThreshold::Fraction(n.into()))
            }
            fn visit_f64<E: de::Error>(self, x: f64) -> std::result::Result<OpThreshold, E> {
                Number::from_f64(x)
                    .map(OpThreshold::Fraction)
                    .ok_or_else(|| E::custom("a threshold is a finite number"))
            }
            fn visit_str<E: de::Error>(self, s: &str) -> std::result::Result<OpThreshold, E> {
                Ok(OpThreshold::Level(s.to_owned()))
            }
        }
        d.deserialize_any(V)
    }
}

/// `add` of a source (`bench::SourceDef`): `source` is its ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddSource {
    pub source: String,
    pub kind: SourceKind,
    /// The plus net, then the minus net.
    pub at: [String; 2],
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub dc: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub ac: Option<Option<String>>,
    /// In degrees, a number.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<f64>")]
    pub ac_phase: Option<Option<Number>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<Wave>")]
    pub wave: Option<Option<Wave>>,
}

/// `set` of a source: the fields given change, `null` removes one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSource {
    pub source: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "SourceKind")]
    pub kind: Option<SourceKind>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "[String; 2]")]
    pub at: Option<[String; 2]>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub dc: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub ac: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<f64>")]
    pub ac_phase: Option<Option<Number>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<Wave>")]
    pub wave: Option<Option<Wave>>,
}

/// `add` of a load (`bench::Load`): `load` is its ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddLoad {
    pub load: String,
    pub kind: LoadKind,
    pub at: [String; 2],
    /// An r, c or l's value (`"4k7"`); a switch takes none.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub value: Option<String>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub on: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub off: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub ron: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub roff: Option<Option<String>>,
}

/// `set` of a load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLoad {
    pub load: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "LoadKind")]
    pub kind: Option<LoadKind>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "[String; 2]")]
    pub at: Option<[String; 2]>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub value: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub on: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub off: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub ron: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub roff: Option<Option<String>>,
}

/// `add` or `set` of a testbench node (`bench::BenchNode`): `node` is
/// its ID, written `node:<id>` where a net is taken.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeOp {
    pub node: String,
    /// What it is.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub description: Option<Option<String>>,
}

/// `remove` of a testbench node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveNode {
    pub node: String,
}

/// `add`, `set` or `remove` of a model file, named by its file
/// (`x.lib`, `lib/<alias>/spice/x.lib`); it has no other field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelOp {
    pub model: String,
}

/// `add` of an analysis (`bench::Analysis`): `analysis` is its ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddAnalysis {
    pub analysis: String,
    pub kind: AnalysisKind,
    /// `dc`: the source swept, by ID.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub source: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub from: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub to: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub step: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u32>")]
    pub points_per_decade: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub stop: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub start: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub max_step: Option<Option<String>>,
    /// `tran` with `stop` `auto`: the latest time it runs to.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub max: Option<Option<String>>,
}

/// `set` of an analysis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAnalysis {
    pub analysis: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "AnalysisKind")]
    pub kind: Option<AnalysisKind>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub source: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub from: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub to: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub step: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<u32>")]
    pub points_per_decade: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub stop: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub start: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub max_step: Option<Option<String>>,
    /// `tran` with `stop` `auto`: the latest time it runs to.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub max: Option<Option<String>>,
}

/// `add` or `set` of a probe (`bench::Probe`): `probe` is its ID; exactly
/// one of `net`, `pin`, `source` (judged once every op is in).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeOp {
    pub probe: String,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub net: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub pin: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub source: Option<Option<String>>,
}

/// `add` of a measure (`bench::Measure`): `measure` is its ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddMeasure {
    pub measure: String,
    /// The probe it reads.
    pub of: String,
    pub what: What,
    /// The analysis it reads, by ID.
    pub analysis: String,
    /// Its value's and limits' unit (`ns`, `V`, `dB`, `%`).
    pub unit: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "OpLimits")]
    pub limits: Option<OpLimits>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub at: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub from: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub to: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<OpThreshold>")]
    pub low: Option<Option<OpThreshold>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<OpThreshold>")]
    pub high: Option<Option<OpThreshold>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub level: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<Edge>")]
    pub edge: Option<Option<Edge>>,
    /// A fraction of the step, a number (0.02 is 2 %).
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<f64>")]
    pub band: Option<Option<Number>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub reference: Option<Option<String>>,
}

/// `set` of a measure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetMeasure {
    pub measure: String,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub of: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "What")]
    pub what: Option<What>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub analysis: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub unit: Option<String>,
    /// `null` removes both limits: the measure then only reports.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<OpLimits>")]
    pub limits: Option<Option<OpLimits>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub at: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub from: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub to: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<OpThreshold>")]
    pub low: Option<Option<OpThreshold>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<OpThreshold>")]
    pub high: Option<Option<OpThreshold>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub level: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<Edge>")]
    pub edge: Option<Option<Edge>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<f64>")]
    pub band: Option<Option<Number>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub reference: Option<Option<String>>,
}

/// `set` without a member: the testbench's own fields. `name` and
/// `ground` can't be removed; `scope` and `limits` can.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetOwn {
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "String")]
    pub ground: Option<String>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub scope: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<OpCaps>")]
    pub limits: Option<Option<OpCaps>>,
}

/// `remove` of a source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveSource {
    pub source: String,
}

/// `remove` of a load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveLoad {
    pub load: String,
}

/// `remove` of an analysis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveAnalysis {
    pub analysis: String,
}

/// `remove` of a probe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveProbe {
    pub probe: String,
}

/// `remove` of a measure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveMeasure {
    pub measure: String,
}

/// One testbench op (`{"op": "add" | "set" | "remove", …}`), by its verb
/// and the member it names: the first of `measure`, `probe`, `analysis`,
/// `load`, `source`, `model`, `node` it has, as `edit::apply` finds it; a `set`
/// with none is [`SimOp::SetOwn`].
#[derive(Clone, Debug, PartialEq)]
pub enum SimOp {
    AddSource(AddSource),
    AddLoad(AddLoad),
    AddModel(ModelOp),
    AddNode(NodeOp),
    AddAnalysis(AddAnalysis),
    AddProbe(ProbeOp),
    AddMeasure(AddMeasure),
    SetSource(SetSource),
    SetLoad(SetLoad),
    SetModel(ModelOp),
    SetNode(NodeOp),
    SetAnalysis(SetAnalysis),
    SetProbe(ProbeOp),
    SetMeasure(SetMeasure),
    SetOwn(SetOwn),
    RemoveSource(RemoveSource),
    RemoveLoad(RemoveLoad),
    RemoveModel(ModelOp),
    RemoveNode(RemoveNode),
    RemoveAnalysis(RemoveAnalysis),
    RemoveProbe(RemoveProbe),
    RemoveMeasure(RemoveMeasure),
}

/// What an `add` or a `remove` without a member is told.
const MEMBERS: &str = "one of `measure`, `probe`, `analysis`, `load`, `source`, `model`, `node`";

impl SimOp {
    /// Its verb, and its fields less `op`.
    fn parts(&self) -> (&'static str, serde_json::Result<Value>) {
        use SimOp as O;
        use serde_json::to_value as v;
        match self {
            O::AddSource(o) => ("add", v(o)),
            O::AddLoad(o) => ("add", v(o)),
            O::AddModel(o) => ("add", v(o)),
            O::AddNode(o) => ("add", v(o)),
            O::AddAnalysis(o) => ("add", v(o)),
            O::AddProbe(o) => ("add", v(o)),
            O::AddMeasure(o) => ("add", v(o)),
            O::SetSource(o) => ("set", v(o)),
            O::SetLoad(o) => ("set", v(o)),
            O::SetModel(o) => ("set", v(o)),
            O::SetNode(o) => ("set", v(o)),
            O::SetAnalysis(o) => ("set", v(o)),
            O::SetProbe(o) => ("set", v(o)),
            O::SetMeasure(o) => ("set", v(o)),
            O::SetOwn(o) => ("set", v(o)),
            O::RemoveSource(o) => ("remove", v(o)),
            O::RemoveLoad(o) => ("remove", v(o)),
            O::RemoveModel(o) => ("remove", v(o)),
            O::RemoveNode(o) => ("remove", v(o)),
            O::RemoveAnalysis(o) => ("remove", v(o)),
            O::RemoveProbe(o) => ("remove", v(o)),
            O::RemoveMeasure(o) => ("remove", v(o)),
        }
    }
}

impl Serialize for SimOp {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        let (verb, fields) = self.parts();
        let mut m = Map::new();
        m.insert("op".to_owned(), Value::String(verb.to_owned()));
        match fields.map_err(<S::Error as serde::ser::Error>::custom)? {
            Value::Object(f) => m.extend(f),
            _ => unreachable!("an op's fields are an object"),
        }
        m.serialize(s)
    }
}

impl<'de> Deserialize<'de> for SimOp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<SimOp, D::Error> {
        use SimOp as O;
        use de::Error as _;
        let mut m = Map::<String, Value>::deserialize(d)?;
        let verb = match m.remove("op") {
            Some(Value::String(s)) => s,
            Some(_) => {
                at_op();
                return Err(D::Error::custom(
                    "invalid type: op, expected one of `add`, `set`, `remove`",
                ));
            }
            None => return Err(D::Error::missing_field("op")),
        };
        let member = COLLECTIONS
            .iter()
            .map(|(k, _, _)| *k)
            .find(|k| m.contains_key(*k));
        let v = Value::Object(m);
        let read = match (verb.as_str(), member) {
            ("add", Some("source")) => nested(v).map(O::AddSource),
            ("add", Some("load")) => nested(v).map(O::AddLoad),
            ("add", Some("model")) => nested(v).map(O::AddModel),
            ("add", Some("node")) => nested(v).map(O::AddNode),
            ("add", Some("analysis")) => nested(v).map(O::AddAnalysis),
            ("add", Some("probe")) => nested(v).map(O::AddProbe),
            ("add", Some("measure")) => nested(v).map(O::AddMeasure),
            ("set", Some("source")) => nested(v).map(O::SetSource),
            ("set", Some("load")) => nested(v).map(O::SetLoad),
            ("set", Some("model")) => nested(v).map(O::SetModel),
            ("set", Some("node")) => nested(v).map(O::SetNode),
            ("set", Some("analysis")) => nested(v).map(O::SetAnalysis),
            ("set", Some("probe")) => nested(v).map(O::SetProbe),
            ("set", Some("measure")) => nested(v).map(O::SetMeasure),
            ("set", None) => nested(v).map(O::SetOwn),
            ("remove", Some("source")) => nested(v).map(O::RemoveSource),
            ("remove", Some("load")) => nested(v).map(O::RemoveLoad),
            ("remove", Some("model")) => nested(v).map(O::RemoveModel),
            ("remove", Some("node")) => nested(v).map(O::RemoveNode),
            ("remove", Some("analysis")) => nested(v).map(O::RemoveAnalysis),
            ("remove", Some("probe")) => nested(v).map(O::RemoveProbe),
            ("remove", Some("measure")) => nested(v).map(O::RemoveMeasure),
            ("add" | "set" | "remove", _) => {
                at_op();
                return Err(D::Error::custom(format!(
                    "{verb} names a member, expected {MEMBERS}"
                )));
            }
            (other, _) => {
                at_op();
                return Err(D::Error::unknown_variant(other, &["add", "set", "remove"]));
            }
        };
        read.map_err(D::Error::custom)
    }
}

impl JsonSchema for SimOp {
    fn schema_name() -> Cow<'static, str> {
        "SimOp".into()
    }

    fn json_schema(g: &mut SchemaGenerator) -> Schema {
        /// `T`'s own schema with its `op` added first, as a required
        /// constant (its fields deny any other).
        fn tagged<T: JsonSchema>(g: &mut SchemaGenerator, verb: &str) -> Value {
            let mut s = T::json_schema(g);
            let o = s.ensure_object();
            if let Some(p) = o
                .entry("properties")
                .or_insert_with(|| json!({}))
                .as_object_mut()
            {
                let fields = std::mem::take(p);
                p.insert("op".to_owned(), json!({"type": "string", "const": verb}));
                p.extend(fields);
            }
            if let Some(r) = o
                .entry("required")
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                r.insert(0, json!("op"));
            }
            s.to_value()
        }
        let ops = vec![
            tagged::<AddSource>(g, "add"),
            tagged::<AddLoad>(g, "add"),
            tagged::<ModelOp>(g, "add"),
            tagged::<NodeOp>(g, "add"),
            tagged::<AddAnalysis>(g, "add"),
            tagged::<ProbeOp>(g, "add"),
            tagged::<AddMeasure>(g, "add"),
            tagged::<SetSource>(g, "set"),
            tagged::<SetLoad>(g, "set"),
            tagged::<ModelOp>(g, "set"),
            tagged::<NodeOp>(g, "set"),
            tagged::<SetAnalysis>(g, "set"),
            tagged::<ProbeOp>(g, "set"),
            tagged::<SetMeasure>(g, "set"),
            tagged::<SetOwn>(g, "set"),
            tagged::<RemoveSource>(g, "remove"),
            tagged::<RemoveLoad>(g, "remove"),
            tagged::<ModelOp>(g, "remove"),
            tagged::<RemoveNode>(g, "remove"),
            tagged::<RemoveAnalysis>(g, "remove"),
            tagged::<RemoveProbe>(g, "remove"),
            tagged::<RemoveMeasure>(g, "remove"),
        ];
        json_schema!({
            "description": "A testbench op: add, set or remove a member, named by the first of measure, probe, analysis, load, source, model, node the op has (its ID; a model's file), its other keys the member's fields; or set the testbench's own name, ground, scope or limits. null removes an optional field. Values are text with their units (\"3.3 V\", \"4k7\").",
            "oneOf": ops
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use crate::input::{Ops, read, values};
    use crate::sim::bench::{Bench, KIND, tests::i2c};
    use serde_json::{Value, json};

    fn back<T: Serialize>(t: &T) -> Value {
        serde_json::to_value(t).unwrap()
    }

    #[test]
    fn limits_caps_and_thresholds_keep_their_numbers_and_nulls() {
        for v in [
            json!({"max": 1000}),
            json!({"min": -3, "max": 0}),
            json!({"min": -0.1, "max": 0.1}),
            json!({"min": 2.45, "max": 2.55}),
            json!({"min": null}),
            json!({}),
        ] {
            let l: OpLimits = read(v.clone(), "/limits").unwrap();
            assert_eq!(back(&l), v);
        }
        let l: OpLimits = read(json!({"min": null}), "/limits").unwrap();
        assert_eq!((l.min, l.max), (Some(None), None));
        for v in [
            json!({"time_points": 200000, "elements": null}),
            json!({"freq_points": 1, "sweep_points": 2}),
        ] {
            let c: OpCaps = read(v.clone(), "/limits").unwrap();
            assert_eq!(back(&c), v);
        }
        for v in [json!(0.3), json!(1), json!(0), json!("0.99 V")] {
            let t: OpThreshold = read(v.clone(), "/low").unwrap();
            assert_eq!(back(&t), v);
        }
        let e = read::<OpThreshold>(json!(true), "/low").unwrap_err();
        assert_eq!(e.details["pointer"], "/low");
        assert_eq!(
            e.details["wanted"],
            "a fraction (a bare number) or a level with its unit (\"0.99 V\")"
        );
        let e = read::<OpCaps>(json!({"time_point": 1}), "/limits").unwrap_err();
        assert_eq!(e.details["pointer"], "/limits/time_point");
        assert_eq!(
            e.details["known"],
            json!(["time_points", "freq_points", "sweep_points", "elements"])
        );
        let e = read::<OpLimits>(json!({"max": "1"}), "/limits").unwrap_err();
        assert_eq!(e.details["pointer"], "/limits/max");
        assert_eq!(e.details["wanted"], "a JSON number");
    }

    /// Every op shape the tests, the skills, the smoke script and `sim
    /// create --help` use, and one of each set and remove.
    fn every_shape() -> Vec<Value> {
        vec![
            json!({"op": "add", "source": "vdd", "kind": "v", "at": ["rail:v3v3", "rail:gnd"], "dc": "3.3 V"}),
            json!({"op": "add", "source": "vin", "kind": "v", "at": ["rail:vin", "rail:gnd"],
                   "wave": {"pulse": ["0", "5 V", "0", "1 ns", "1 ns", "1 s", "2 s"]}}),
            json!({"op": "add", "source": "vac", "kind": "v", "at": ["in", "rail:gnd"], "ac": "1 V", "ac_phase": 90}),
            json!({"op": "add", "source": "isin", "kind": "i", "at": ["a", "rail:gnd"],
                   "wave": {"sin": ["0", "1 mA", "1 kHz", "0", "100 Hz", "90"]}}),
            json!({"op": "add", "source": "vexp", "kind": "v", "at": ["a", "rail:gnd"], "wave": {"exp": ["0 V", "1 V"]}}),
            json!({"op": "add", "source": "vpwl", "kind": "v", "at": ["a", "rail:gnd"],
                   "wave": {"pwl": [["0 s", "0 V"], ["1 us", "3.3 V"]]}}),
            json!({"op": "add", "source": "vnull", "kind": "v", "at": ["a", "rail:gnd"], "dc": null}),
            json!({"op": "add", "load": "cbus", "kind": "c", "at": ["board:sda", "rail:gnd"], "value": "50 pF"}),
            json!({"op": "add", "load": "s1", "kind": "s", "at": ["sda", "rail:gnd"], "off": "1 us", "ron": "10 ohm"}),
            json!({"op": "add", "load": "s2", "kind": "s", "at": ["scl", "rail:gnd"], "on": "1 us",
                   "ron": "1 Mohm", "roff": "1k"}),
            json!({"op": "add", "model": "ryu_i2c.lib"}),
            json!({"op": "add", "node": "drv"}),
            json!({"op": "add", "node": "flt", "description": "the probe's RC filter"}),
            json!({"op": "add", "source": "pull", "kind": "v", "at": ["node:drv", "rail:gnd"],
                   "wave": {"pulse": ["3.3 V", "0", "0", "1 ns", "1 ns", "1 us", "2 us"]}}),
            json!({"op": "add", "analysis": "op", "kind": "op"}),
            json!({"op": "add", "analysis": "dc", "kind": "dc", "source": "vdd", "from": "0 V", "to": "3.3 V",
                   "step": "0.1 V"}),
            json!({"op": "add", "analysis": "ac", "kind": "ac", "from": "10 Hz", "to": "100 kHz",
                   "points_per_decade": 100}),
            json!({"op": "add", "analysis": "tran", "kind": "tran", "stop": "50 us", "max_step": "100 ns"}),
            json!({"op": "add", "analysis": "t2", "kind": "tran", "stop": "100 us", "step": "1 us", "start": "1 us"}),
            json!({"op": "add", "analysis": "t3", "kind": "tran", "stop": "auto", "max": "1 ms"}),
            json!({"op": "add", "probe": "out", "net": "out"}),
            json!({"op": "add", "probe": "ir2", "pin": "r2/1"}),
            json!({"op": "add", "probe": "iv", "source": "vin"}),
            json!({"op": "add", "measure": "rise", "of": "sda", "what": "rise_time", "analysis": "tran",
                   "unit": "ns", "low": 0.3, "high": 0.7, "limits": {"max": 1000}}),
            json!({"op": "add", "measure": "sda_rise", "of": "sda", "what": "rise_time", "analysis": "tran",
                   "unit": "ns", "from": "1 us", "low": "0.99 V", "high": "2.31 V", "limits": {"max": 1000}}),
            json!({"op": "add", "measure": "g1k", "of": "out", "reference": "in", "what": "gain_at",
                   "analysis": "ac", "unit": "dB", "at": "1 kHz", "limits": {"min": -3, "max": 0}}),
            json!({"op": "add", "measure": "g100", "of": "out", "reference": "in", "what": "gain_at",
                   "analysis": "ac", "unit": "dB", "at": "100 Hz", "limits": {"min": -0.1, "max": 0.1}}),
            json!({"op": "add", "measure": "bw", "of": "out", "reference": "in", "what": "bandwidth_3db",
                   "analysis": "ac", "unit": "Hz", "limits": {"min": 1000, "max": 1300}}),
            json!({"op": "add", "measure": "late", "of": "out", "what": "crossing", "analysis": "tran",
                   "unit": "us", "level": "9 V", "edge": "rise"}),
            json!({"op": "add", "measure": "final", "of": "out", "what": "value_at", "analysis": "tran",
                   "at": "50 us", "unit": "V", "limits": {"min": 2.45, "max": 2.55}}),
            json!({"op": "add", "measure": "settle", "of": "out", "what": "settling", "analysis": "tran",
                   "unit": "us", "band": 0.02}),
            json!({"op": "add", "measure": "d", "of": "out", "what": "delay", "analysis": "tran", "unit": "ns",
                   "reference": "in", "level": "1.65 V", "edge": "either", "limits": {"min": null}}),
            json!({"op": "add", "measure": "top", "of": "isup", "what": "max", "analysis": "dc", "unit": "mA"}),
            json!({"op": "set", "measure": "rise", "limits": {"max": 300}, "low": null, "high": null}),
            json!({"op": "set", "measure": "rise", "analysis": "ac"}),
            json!({"op": "set", "measure": "rise", "limits": null, "what": "fall_time"}),
            json!({"op": "set", "analysis": "tran", "stop": "40 us"}),
            json!({"op": "set", "analysis": "tran", "stop": "auto", "max": "2 ms"}),
            json!({"op": "set", "analysis": "t3", "stop": "40 us", "max": null}),
            json!({"op": "set", "node": "drv", "description": null}),
            json!({"op": "set", "probe": "sda", "net": "scl"}),
            json!({"op": "set", "source": "vdd", "dc": "5 V", "wave": null}),
            json!({"op": "set", "load": "cbus", "value": "100 pF"}),
            json!({"op": "set", "model": "ryu_i2c.lib"}),
            json!({"op": "set", "name": "I2C bus", "scope": "s1"}),
            json!({"op": "set", "ground": "rail:gnd", "limits": {"time_points": 200000, "elements": null}}),
            json!({"op": "set", "scope": null, "limits": null}),
            json!({"op": "remove", "load": "cbus"}),
            json!({"op": "remove", "probe": "sda"}),
            json!({"op": "remove", "measure": "rise"}),
            json!({"op": "remove", "analysis": "tran"}),
            json!({"op": "remove", "source": "vdd"}),
            json!({"op": "remove", "model": "ryu_i2c.lib"}),
            json!({"op": "remove", "node": "drv"}),
        ]
    }

    #[test]
    fn every_op_reads_and_writes_back_the_same() {
        let list = Value::Array(every_shape());
        let ops: Ops<SimOp> = read(list.clone(), "/ops").unwrap();
        assert_eq!(ops.0.len(), every_shape().len());
        assert_eq!(Value::Array(values(&ops.0)), list);
        // One op alone is a list of one.
        let one = every_shape()[0].clone();
        let ops: Ops<SimOp> = read(one.clone(), "/ops").unwrap();
        assert_eq!(values(&ops.0), vec![one]);
    }

    #[test]
    fn an_op_names_its_member_as_the_walker_does() {
        let one = |v: Value| read::<SimOp>(v, "/ops/0").unwrap();
        // A measure's `analysis`, a probe's or a sweep's `source`, are fields.
        assert!(matches!(
            one(
                json!({"op": "add", "measure": "m", "of": "p", "what": "max", "analysis": "dc", "unit": "V"})
            ),
            SimOp::AddMeasure(_)
        ));
        assert!(matches!(
            one(json!({"op": "add", "probe": "i", "source": "vdd"})),
            SimOp::AddProbe(_)
        ));
        assert!(matches!(
            one(
                json!({"op": "add", "analysis": "dc", "kind": "dc", "source": "vdd", "from": "0 V",
                       "to": "1 V", "step": "0.1 V"})
            ),
            SimOp::AddAnalysis(_)
        ));
        assert!(matches!(
            one(json!({"op": "set", "ground": "rail:gnd"})),
            SimOp::SetOwn(_)
        ));
        assert!(matches!(one(json!({"op": "set"})), SimOp::SetOwn(_)));
        assert!(matches!(
            one(json!({"op": "remove", "model": "x.lib"})),
            SimOp::RemoveModel(_)
        ));
        // A source at a node is a source; a node alone is a node.
        assert!(matches!(
            one(json!({"op": "add", "source": "v", "kind": "v", "at": ["node:drv", "rail:gnd"]})),
            SimOp::AddSource(_)
        ));
        assert!(matches!(
            one(json!({"op": "add", "node": "drv"})),
            SimOp::AddNode(_)
        ));
    }

    /// The JSON `apply` sees from typed ops makes the same testbench the
    /// JSON did (`edit.rs`'s own ops).
    #[test]
    fn typed_ops_apply_as_their_json_did() {
        let b: Bench = crate::doc::from_value(i2c(), "sims/x.json", KIND, 1).unwrap();
        let raw = vec![
            json!({"op": "add", "probe": "scl", "net": "board:scl"}),
            json!({"op": "set", "measure": "rise", "limits": {"max": 300}, "low": null, "high": null}),
            json!({"op": "remove", "load": "cbus"}),
            json!({"op": "add", "model": "ryu_i2c.lib"}),
            json!({"op": "set", "analysis": "tran", "stop": "40 us"}),
            json!({"op": "set", "name": "I2C bus", "scope": "s1"}),
            json!({"op": "add", "analysis": "dc", "kind": "dc", "source": "vdd",
                   "from": "0 V", "to": "3.3 V", "step": "0.1 V"}),
            json!({"op": "add", "measure": "top", "of": "isup", "what": "max",
                   "analysis": "dc", "unit": "mA"}),
            json!({"op": "add", "node": "drv", "description": "a driver behind 25 ohm"}),
            json!({"op": "add", "source": "pull", "kind": "v", "at": ["node:drv", "rail:gnd"],
                   "dc": "3.3 V"}),
            json!({"op": "add", "load": "rdrv", "kind": "r", "at": ["node:drv", "sda"],
                   "value": "25 ohm"}),
            json!({"op": "add", "analysis": "t3", "kind": "tran", "stop": "auto", "max": "1 ms"}),
        ];
        let ops: Ops<SimOp> = read(Value::Array(raw.clone()), "/ops").unwrap();
        let typed = values(&ops.0);
        assert_eq!(typed, raw);
        assert_eq!(
            super::super::edit::apply(&b, &typed).unwrap(),
            super::super::edit::apply(&b, &raw).unwrap()
        );
    }

    #[test]
    fn a_bad_op_is_refused_at_the_field_at_fault() {
        let ok = json!({"op": "remove", "load": "cbus"});
        let err = |op: Value| read::<Ops<SimOp>>(json!([ok, op]), "/ops").unwrap_err();
        let e = err(json!({"op": "set", "measure": "rise", "what": "nope"}));
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["pointer"], "/ops/1/what");
        assert_eq!(
            e.details["known"],
            json!([
                "value_at",
                "min",
                "max",
                "average",
                "rms",
                "rise_time",
                "fall_time",
                "delay",
                "overshoot",
                "settling",
                "gain_at",
                "phase_at",
                "bandwidth_3db",
                "crossing"
            ])
        );
        let e = err(json!({"op": "set", "probe": "sda", "load": "cbus"}));
        assert_eq!(e.details["pointer"], "/ops/1/load");
        assert_eq!(e.details["known"], json!(["probe", "net", "pin", "source"]));
        let e = err(json!({"op": "add", "probe": "p", "id": "x"}));
        assert_eq!(e.details["pointer"], "/ops/1/id");
        let e = err(json!({"op": "add", "source": "v1", "kind": "x", "at": ["a", "b"]}));
        assert_eq!(e.details["pointer"], "/ops/1/kind");
        assert_eq!(e.details["known"], json!(["v", "i"]));
        let e = err(json!({"op": "add", "source": "v1", "kind": "v", "at": ["a"]}));
        assert_eq!(e.details["pointer"], "/ops/1/at");
        assert_eq!(e.details["wanted"], "an array of length 2");
        let e =
            err(json!({"op": "add", "measure": "m", "of": "p", "what": "max", "analysis": "a"}));
        assert_eq!(e.details["pointer"], "/ops/1/unit");
        assert_eq!(e.details["wanted"], "the field");
        let e = err(
            json!({"op": "add", "measure": "m", "of": "p", "what": "max", "analysis": "a",
                           "unit": "V", "limits": {"max": "1"}}),
        );
        assert_eq!(e.details["pointer"], "/ops/1/limits/max");
        assert_eq!(e.details["wanted"], "a JSON number");
        let e = err(json!({"op": "set", "ground": null}));
        assert_eq!(e.details["pointer"], "/ops/1/ground");
        let e = err(json!({"op": "set", "measure": "rise", "of": null}));
        assert_eq!(e.details["pointer"], "/ops/1/of");
        let e = err(json!({"op": "set", "design": "x"}));
        assert_eq!(e.details["pointer"], "/ops/1/design");
        assert_eq!(
            e.details["known"],
            json!(["name", "ground", "scope", "limits"])
        );
        let e = err(json!({"op": "add", "ground": "x"}));
        assert_eq!(e.details["pointer"], "/ops/1/op");
        assert_eq!(
            e.details["wanted"],
            "one of `measure`, `probe`, `analysis`, `load`, `source`, `model`, `node`"
        );
        let e = err(json!({"op": "move", "probe": "sda"}));
        assert_eq!(e.details["pointer"], "/ops/1/op");
        assert_eq!(e.details["known"], json!(["add", "set", "remove"]));
        let e = err(json!({"probe": "sda"}));
        assert_eq!(e.details["pointer"], "/ops/1/op");
        let e = err(json!("add"));
        assert_eq!(e.details["pointer"], "/ops/1");
    }

    #[test]
    fn the_schema_tags_each_op_and_names_its_fields() {
        let s = schemars::schema_for!(Ops<SimOp>).to_value().to_string();
        for word in [
            "\"const\":\"add\"",
            "\"const\":\"set\"",
            "\"const\":\"remove\"",
            "\"points_per_decade\"",
            "\"bandwidth_3db\"",
            "\"pwl\"",
            "\"ac_phase\"",
            "\"time_points\"",
            "\"description\"",
            "\"max\"",
        ] {
            assert!(s.contains(word), "{word}: {s}");
        }
    }

    /// `sim create --ops`' and `sim edit --ops`' examples read, and the
    /// wire reads the same type: a lone op is a list of one, a fault is
    /// `invalid_document` below the params, and no ops are left out.
    #[test]
    fn the_flags_and_the_wire_read_sim_ops_typed() {
        use crate::proto::Request;
        for long in ["sim create", "sim edit"] {
            let f = crate::schema::flag(long, "ops").expect(long);
            (f.check)((f.example)()).unwrap();
        }
        let e = Request::from_rpc(
            "sim.edit",
            Some(json!({"sim": "t", "ops": [{"op": "set", "probe": "sda", "nett": "scl"}]})),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert_eq!(e.details["pointer"], "/ops/0/nett");
        let op = json!({"op": "add", "probe": "sda", "net": "sda"});
        let r = Request::from_rpc(
            "sim.create",
            Some(json!({"name": "T", "ground": "rail:gnd", "ops": op})),
        )
        .unwrap();
        let Request::SimCreate { ops, .. } = r else {
            panic!("sim.create")
        };
        assert_eq!(values(&ops.0), vec![op]);
        let r = Request::from_rpc("sim.edit", Some(json!({"sim": "t", "ops": []}))).unwrap();
        assert!(
            serde_json::to_value(&r).unwrap()["params"]
                .get("ops")
                .is_none()
        );
    }
}
