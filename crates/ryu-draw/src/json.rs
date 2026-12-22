//! Items as JSON, for a window to paint them (ryueda 20.F): what
//! ryucad's `drawing.get --items` and ryueda's `board.document.show
//! --items` send, and `ryu_app::sheet` reads back. Behind the `json`
//! feature, so the default build has no serde.
//!
//! A path is `{"path": {"start", "segments", "closed"}, "stroke"?: {"colour",
//! "width", "dash"}, "fill"?}`, each segment one of `{"line": P}`,
//! `{"arc": {centre, radius, from, sweep}}`, `{"ellipse": {centre, a, b,
//! from, sweep}}` or `{"bezier": {points, weights}}`; a text is `{"text",
//! "at", "size", "angle", "anchor": "start"|"middle"|"end", "colour"}`.
//! Colours are `#rrggbb`.

use crate::{Anchor, Item, Segment};
use serde_json::{Value, json};

/// `it` as JSON.
pub fn item(it: &Item) -> Value {
    match it {
        Item::Path { path, stroke, fill } => {
            let segments: Vec<Value> = path
                .segments
                .iter()
                .map(|s| match s {
                    Segment::Line(p) => json!({"line": p}),
                    Segment::Arc { centre, radius, from, sweep } => {
                        json!({"arc": {"centre": centre, "radius": radius, "from": from, "sweep": sweep}})
                    }
                    Segment::Ellipse { centre, a, b, from, sweep } => {
                        json!({"ellipse": {"centre": centre, "a": a, "b": b, "from": from, "sweep": sweep}})
                    }
                    Segment::Bezier { points, weights } => {
                        json!({"bezier": {"points": points, "weights": weights}})
                    }
                })
                .collect();
            let mut v =
                json!({"path": {"start": path.start, "segments": segments, "closed": path.closed}});
            if let Some(s) = stroke {
                v["stroke"] =
                    json!({"colour": s.colour.to_hex(), "width": s.width, "dash": s.dash});
            }
            if let Some(f) = fill {
                v["fill"] = json!(f.to_hex());
            }
            v
        }
        Item::Text {
            text,
            at,
            size,
            angle,
            anchor,
            colour,
        } => json!({
            "text": text, "at": at, "size": size, "angle": angle,
            "anchor": match anchor {
                Anchor::Start => "start",
                Anchor::Middle => "middle",
                Anchor::End => "end",
            },
            "colour": colour.to_hex(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Colour, LineKind, Path, Standard};

    /// A stroked circle and a text, as a window reads them.
    #[test]
    fn a_path_and_a_text_read_as_a_window_reads_them() {
        let mut s = Standard::Iso.stroke(LineKind::Thin);
        s.colour = Colour(0xc0, 0x40, 0x00);
        let circle = Item::Path {
            path: Path::circle([1.0, 2.0], 0.5),
            stroke: Some(s),
            fill: None,
        };
        let v = item(&circle);
        assert_eq!(v["path"]["start"], json!([1.5, 2.0]));
        assert_eq!(v["path"]["closed"], json!(true));
        assert_eq!(v["stroke"]["colour"], "#c04000");
        assert_eq!(v["path"]["segments"][0]["arc"]["radius"], json!(0.5));
        assert!(v.get("fill").is_none());
        let text = Item::Text {
            text: "R1".into(),
            at: [3.0, 4.0],
            size: 2.5,
            angle: 0.0,
            anchor: Anchor::Middle,
            colour: Colour(0, 0, 0),
        };
        assert_eq!(
            item(&text),
            json!({"text": "R1", "at": [3.0, 4.0], "size": 2.5, "angle": 0.0, "anchor": "middle", "colour": "#000000"})
        );
    }
}
