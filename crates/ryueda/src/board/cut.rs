//! A footprint's edge cuts (ryueda 9.A, design 1037): the closed loops
//! its `edge` graphics make, in the footprint's frame, chained as a
//! courtyard's are. Widths and fills don't matter: the cut is the loop.

use crate::footprint::{Footprint, Graphic};
use ryu_board::geom::Region;

/// The loops some graphics make, counterclockwise, and why any didn't
/// close.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loops {
    pub regions: Vec<Region>,
    pub open: Vec<String>,
}

pub use super::courtyard::loops;

/// The footprint's `edge` graphics, in ID order.
pub fn edge_graphics(f: &Footprint) -> Vec<&Graphic> {
    f.graphics.values().filter(|g| g.layer == "edge").collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edge(v: serde_json::Value) -> Graphic {
        let mut v = v;
        v["layer"] = json!("edge");
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn rects_circles_and_polygons_close_themselves() {
        let g = [
            edge(
                json!({"type": "rect", "start": [0, 0], "end": [2_000_000, 1_000_000], "width_nm": 50_000}),
            ),
            edge(
                json!({"type": "circle", "center": [5_000_000, 0], "radius_nm": 500_000, "width_nm": 50_000}),
            ),
            edge(
                json!({"type": "polygon", "points": [[0, 3_000_000], [1_000_000, 3_000_000], [0, 4_000_000]], "width_nm": 50_000, "fill": true}),
            ),
        ];
        let got = loops(&g.iter().collect::<Vec<_>>());
        assert_eq!(got.open, Vec::<String>::new());
        assert_eq!(got.regions.len(), 3);
        assert!(
            got.regions.iter().all(|r| r.outer.area2() > 0.0),
            "counterclockwise"
        );
    }

    #[test]
    fn lines_and_arcs_chain_either_way_round() {
        // A slot: two lines and two arcs, the second line drawn backwards.
        let g = [
            edge(
                json!({"type": "line", "start": [0, 0], "end": [2_000_000, 0], "width_nm": 50_000}),
            ),
            edge(
                json!({"type": "arc", "start": [2_000_000, 0], "mid": [2_500_000, 500_000], "end": [2_000_000, 1_000_000], "width_nm": 50_000}),
            ),
            edge(
                json!({"type": "line", "start": [0, 1_000_000], "end": [2_000_000, 1_000_000], "width_nm": 50_000}),
            ),
            edge(
                json!({"type": "arc", "start": [0, 1_000_000], "mid": [-500_000, 500_000], "end": [0, 0], "width_nm": 50_000}),
            ),
        ];
        let got = loops(&g.iter().collect::<Vec<_>>());
        assert_eq!(got.regions.len(), 1);
        assert!(got.open.is_empty());
        assert_eq!(got.regions[0].outer.edges().len(), 4, "arcs kept as arcs");
    }

    #[test]
    fn a_chain_that_doesnt_close_is_open_and_named() {
        let g = [edge(
            json!({"type": "line", "start": [0, 0], "end": [1_000_000, 0], "width_nm": 1}),
        )];
        let got = loops(&g.iter().collect::<Vec<_>>());
        assert!(got.regions.is_empty());
        assert_eq!(got.open, ["a chain of lines and arcs that doesn't close"]);
    }
}
