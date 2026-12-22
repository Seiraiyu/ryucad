//! Rooms (ryueda 16.E, design 1360's placement): an area of the board,
//! the sides it holds, the parts that belong in it, and whether anything
//! else may enter. A room is also a rule scope, `{"region": ID}`.

use super::file::{Contour, PlacementSide};
use crate::fault::Fault;
use crate::query::Query;
use serde::{Deserialize, Serialize};

pub const ROOM_KIND: &str = "ryueda.room";
pub const ROOM_FORMAT: u64 = 1;

/// `boards/<id>/rooms/<room>.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Room {
    pub contour: Contour,
    /// The sides the room holds; empty is both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<PlacementSide>,
    /// The parts that belong in it (a query over parts).
    pub parts: Query,
    /// Nothing else may enter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strict: bool,
}

impl Room {
    /// Whether it holds a part on `side`.
    pub fn holds(&self, side: PlacementSide) -> bool {
        self.sides.is_empty() || self.sides.contains(&side)
    }
}

/// A room's own faults: its contour's (as a keepout's), a side listed
/// twice, and a `parts` query using anything but part terms.
pub fn judge(r: &Room) -> Vec<Fault> {
    let mut out: Vec<Fault> = super::keepout::contour_fault(&r.contour, "a room's contour")
        .into_iter()
        .collect();
    if r.sides.len() == 2 && r.sides[0] == r.sides[1] {
        out.push(
            Fault::error(
                crate::error::Code::InvalidDocument,
                "a room lists each side once",
            )
            .with("pointer", "/sides"),
        );
    }
    out.extend(super::rules::part_query_fault(&r.parts, "/parts"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use serde_json::json;

    fn square() -> serde_json::Value {
        json!({"start": [0, 0], "edges": [
            {"type": "line", "to": [20000000, 0]},
            {"type": "line", "to": [20000000, 10000000]},
            {"type": "line", "to": [0, 10000000]},
            {"type": "line", "to": [0, 0]}]})
    }

    #[test]
    fn a_room_reads_and_writes_canonically() {
        let v = json!({"kind": ROOM_KIND, "format": 1, "contour": square(),
            "sides": ["top"], "parts": {"part": "U*"}, "strict": true});
        let r: Room = crate::doc::from_value(v.clone(), "r.json", ROOM_KIND, 1).unwrap();
        assert_eq!(r.sides, vec![PlacementSide::Top]);
        assert!(r.strict && r.holds(PlacementSide::Top) && !r.holds(PlacementSide::Bottom));
        assert_eq!(crate::doc::to_value(&r, ROOM_KIND, 1), v);
        assert!(judge(&r).is_empty());
        let plain = json!({"kind": ROOM_KIND, "format": 1, "contour": square(),
            "parts": {"part": "U*"}});
        let r: Room = crate::doc::from_value(plain.clone(), "r.json", ROOM_KIND, 1).unwrap();
        assert!(!r.strict && r.holds(PlacementSide::Bottom));
        assert_eq!(crate::doc::to_value(&r, ROOM_KIND, 1), plain);
    }

    #[test]
    fn a_rooms_parts_query_takes_part_terms_only() {
        let mut r: Room = serde_json::from_value(json!({"contour": square(),
            "parts": {"net": "GND"}, "sides": ["top", "top"]}))
        .unwrap();
        let f = judge(&r);
        let got: Vec<(Code, &str)> = f
            .iter()
            .map(|x| (x.error.code, x.error.details["pointer"].as_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                (Code::InvalidDocument, "/sides"),
                (Code::InvalidDocument, "/parts"),
            ]
        );
        r.contour.edges.truncate(1);
        assert_eq!(judge(&r)[0].error.code, Code::BoardContourInvalid);
    }
}
