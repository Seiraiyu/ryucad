//! Who else is attached, and what each selects, highlights, says and
//! shows: `ryu_app::people`', with what a ryueda window shows
//! ([`SheetView`], and [`BoardView`] when a board is shown).

use serde_json::Value;

use crate::core::board::Side;

pub use ryu_app::people::Highlight;

/// Where a participant's window looks (`view.set`, `view.show`), read
/// from their JSON: `design`, `block`, `sheet`, `layer`, `camera`,
/// `board` and `shown_by`, each `None` where unset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetView {
    pub design: Option<String>,
    pub block: Option<String>,
    pub sheet: Option<String>,
    pub layer: Option<String>,
    /// `(centre_nm, zoom_nm_per_pt)`.
    pub camera: Option<([i64; 2], i64)>,
    pub shown_by: Option<String>,
    /// The revision the participant compares against (`compare.set`).
    pub compare: Option<String>,
    /// The board the participant's window shows, if it shows one: the
    /// sheet fields then hold the sheet it showed before.
    pub board: Option<BoardView>,
}

/// A board as a participant's window shows it (`board` in their view).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoardView {
    pub id: String,
    pub side: Side,
    /// The layers shown; empty for the window's preset.
    pub layers: Vec<String>,
    /// The current copper layer (ryueda 19.B).
    pub layer: Option<String>,
    /// `(centre_nm, zoom_nm_per_pt)` in the board's frame, y up.
    pub camera: Option<([i64; 2], i64)>,
}

fn camera(c: &Value) -> Option<([i64; 2], i64)> {
    let x = c["centre_nm"][0].as_i64()?;
    let y = c["centre_nm"][1].as_i64()?;
    let z = c["zoom_nm_per_pt"].as_i64()?;
    Some(([x, y], z))
}

impl BoardView {
    fn from_json(v: &Value) -> Option<BoardView> {
        Some(BoardView {
            id: v["id"].as_str()?.to_owned(),
            side: if v["side"] == "bottom" {
                Side::Bottom
            } else {
                Side::Top
            },
            layers: v["layers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(str::to_owned))
                .collect(),
            layer: text(&v["layer"]),
            camera: camera(&v["camera"]),
        })
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

impl ryu_app::people::View for SheetView {
    fn from_json(v: &Value) -> Self {
        let camera = camera(&v["camera"]);
        SheetView {
            design: text(&v["design"]),
            block: text(&v["block"]),
            sheet: text(&v["sheet"]),
            layer: text(&v["layer"]),
            camera,
            shown_by: text(&v["shown_by"]),
            compare: text(&v["compare"]),
            board: BoardView::from_json(&v["board"]),
        }
    }
    /// A participant can be followed once their window shows a sheet or
    /// a board.
    fn followable(&self) -> bool {
        self.board.is_some() || (self.block.is_some() && self.sheet.is_some())
    }
}

pub type Person = ryu_app::people::Person<SheetView>;
pub type People = ryu_app::people::People<SheetView>;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_person_s_sheet_view_reads_through() {
        let mut p = People::default();
        p.reset(&json!([
            {"id": "p-1", "kind": "human", "name": "Dana", "selection": ["top/r1"], "highlights": [],
             "block": "top", "sheet": "s1", "layer": null, "design": "d",
             "camera": {"centre_nm": [10, 20], "zoom_nm_per_pt": 30000}, "shown_by": "p-2",
             "compare": "HEAD"},
            {"id": "p-2", "kind": "agent", "name": "agent", "selection": [], "highlights": []},
            {"id": "p-3", "kind": "agent", "name": "router", "selection": [], "highlights": [],
             "board": {"id": "b1", "side": "bottom", "layers": ["copper.top"], "layer": "copper.in1",
                       "camera": {"centre_nm": [1, 2], "zoom_nm_per_pt": 3}}},
        ]));
        let router = &p.get("p-3").unwrap().view;
        assert_eq!(
            router.board,
            Some(BoardView {
                id: "b1".into(),
                side: Side::Bottom,
                layers: vec!["copper.top".into()],
                layer: Some("copper.in1".into()),
                camera: Some(([1, 2], 3)),
            })
        );
        assert_eq!(p.get("p-1").unwrap().view.board, None);
        let dana = p.get("p-1").unwrap();
        assert_eq!(dana.sheet.as_deref(), Some("s1"));
        assert_eq!(dana.camera, Some(([10, 20], 30_000)));
        assert_eq!(dana.shown_by.as_deref(), Some("p-2"));
        assert_eq!(dana.compare.as_deref(), Some("HEAD"));
        assert_eq!(p.get("p-2").unwrap().view.compare, None);
        use ryu_app::people::View;
        assert!(dana.view.followable() && !p.get("p-2").unwrap().view.followable());
        assert!(router.followable(), "a board alone");
    }
}
