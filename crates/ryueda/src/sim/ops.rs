//! Testbench ops typed (ryueda 15.C, design 1366 phase 7): what `sim
//! create --ops` and `sim edit --ops` hold, and `sim.create`'s and
//! `sim.edit`'s `ops`. Each op reads exactly what [`super::edit::apply`]
//! takes and serializes back to the JSON it read, so `apply` is
//! unchanged. The member an op names is the first of `measure`, `probe`,
//! `analysis`, `load`, `source`, `model` it has (`edit::COLLECTIONS`).
//! `null` removes an optional field, and is kept as `null`. It is
//! refused where the testbench needs the field. Values stay text in
//! their units (`"3.3 V"`, `"4k7"`). Limits, bands, phases and fractions
//! are numbers as given ([`Number`]), so `90` stays `90`.

use crate::input::nullable;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Number;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::read;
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
}
