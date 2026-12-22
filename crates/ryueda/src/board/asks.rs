//! What `board place`, `route`, `pair`, `track add|edit`, `via add` and
//! `hole add` take as JSON (ryueda 15.C, design 1366 phase 7): typed so a
//! fault names its field. Each type serializes to the JSON it read (less
//! `null`s, which the code that applies them reads as absent), so that
//! code reads what it read before.

use crate::input::{Length, Ops};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

/// A point: `[x, y]`, lengths (whole nanometres or quantities).
pub type Point = [Length; 2];

/// `ops` as the list `route::asks` reads, as it did before 15.C.
pub fn list<T: Serialize>(ops: Option<Ops<T>>) -> Option<Value> {
    ops.map(|o| Value::Array(crate::input::values(&o.0)))
}

/// An unplated hole (`board hole add --ops`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HoleAsk {
    pub at: Point,
    pub drill: Length,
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
        assert_eq!(e.details["known"], json!(["at", "drill", "id"]));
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
}
