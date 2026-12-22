//! What `board place`, `route`, `pair`, `track add|edit`, `via add` and
//! `hole add` take as JSON (ryueda 15.C, design 1366 phase 7): typed so a
//! fault names its field. Each type serializes to the JSON it read (less
//! `null`s, which the code that applies them reads as absent), so that
//! code reads what it read before.

use crate::input::{Length, Ops};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
}
