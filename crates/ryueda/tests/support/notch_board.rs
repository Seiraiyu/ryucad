//! The notch board (ryueda 9.A, design 1037): the breakout laid out as
//! its round laid it out (`breakout_board::script()`), its pin header J1
//! given an `edge` rectangle that notches the board's left edge, as a
//! connector's footprint cuts a board. J1 sits at (1.6, 5.5) mm turned
//! 180°, so the rectangle (1.3 to 2.1 mm right of its origin, 1 mm either
//! side) cuts 0.3 mm into the board from x = 0, between y = 4.5 and 6.5
//! mm, clear of J1's pads (from x = 0.75 mm) by more than the edge rule.

#![allow(dead_code)]

/// The board's ID: the breakout's.
pub const BOARD: &str = "q7smdsgi6u";

/// The breakout's footprints, the pin header's with its edge notch.
pub fn footprints() -> Vec<(String, String)> {
    crate::breakout::footprints()
        .into_iter()
        .map(|(path, text)| {
            if !path.ends_with("pinheader_1x04.json") {
                return (path, text);
            }
            let mut f: serde_json::Value = serde_json::from_str(&text).unwrap();
            f["graphics"]["e1"] = serde_json::json!({
                "layer": "edge", "type": "rect",
                "start": [1_300_000, 1_000_000], "end": [2_100_000, -1_000_000],
                "width_nm": 50_000,
            });
            (path, ryueda::canonical::to_string(&f))
        })
        .collect()
}
