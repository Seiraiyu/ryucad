//! The selection filter (ryueda 19.C, #1584): which kinds a click, a
//! hover or a box picks, per canvas, in the query's words; saved for the
//! person as `ui.select_filter` (`{"board": [on…], "sheet": [on…]}`, a
//! canvas left out picking every kind). View state only: never sent.

use ryueda::{FILTER_BOARD, FILTER_SHEET};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Canvas {
    Board,
    Sheet,
}

impl Canvas {
    pub fn words(self) -> &'static [&'static str] {
        match self {
            Canvas::Board => FILTER_BOARD,
            Canvas::Sheet => FILTER_SHEET,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Canvas::Board => "board",
            Canvas::Sheet => "sheet",
        }
    }
}

/// A word's title on the strip.
pub fn title(word: &str) -> &'static str {
    match word {
        "part" => "Parts",
        "pad" => "Pads",
        "track" => "Tracks",
        "via" => "Vias",
        "pour" => "Pours",
        "hole" => "Holes",
        "drawing" => "Drawings",
        "keepout" => "Keepouts",
        "outline" => "Outline",
        "pin" => "Pins",
        "wire" => "Wires",
        "label" => "Labels",
        "port" => "Ports",
        "rail" => "Rails",
        "bus" => "Buses",
        "sheet" => "Sheets",
        "region" => "Regions",
        "note" => "Notes",
        _ => "Other",
    }
}

/// A sheet owner's kind (`component`, `net`, `instance`, …) in the
/// query's words.
pub fn sheet_word(kind: &str) -> &str {
    match kind {
        "component" => "part",
        "net" => "wire",
        "instance" => "sheet",
        k => k,
    }
}

/// The words turned off, per canvas.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    board_off: BTreeSet<String>,
    sheet_off: BTreeSet<String>,
}

impl Filter {
    pub fn from_json(v: &Value) -> Filter {
        let off = |c: Canvas| -> BTreeSet<String> {
            match v.get(c.key()).and_then(Value::as_array) {
                None => BTreeSet::new(),
                Some(on) => c
                    .words()
                    .iter()
                    .filter(|w| !on.iter().any(|x| x.as_str() == Some(**w)))
                    .map(|w| (*w).to_owned())
                    .collect(),
            }
        };
        Filter {
            board_off: off(Canvas::Board),
            sheet_off: off(Canvas::Sheet),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({});
        for c in [Canvas::Board, Canvas::Sheet] {
            if !self.is_all(c) {
                let on: Vec<&str> = c
                    .words()
                    .iter()
                    .copied()
                    .filter(|w| self.on(c, w))
                    .collect();
                v[c.key()] = json!(on);
            }
        }
        v
    }

    fn off(&self, c: Canvas) -> &BTreeSet<String> {
        match c {
            Canvas::Board => &self.board_off,
            Canvas::Sheet => &self.sheet_off,
        }
    }

    /// Whether word `w` is picked on canvas `c`.
    pub fn on(&self, c: Canvas, w: &str) -> bool {
        !self.off(c).contains(w)
    }

    /// Whether a board owner of `kind` is picked.
    pub fn board(&self, kind: &str) -> bool {
        self.on(Canvas::Board, kind)
    }

    /// Whether a sheet owner of `kind` (the scene's word) is picked.
    pub fn sheet(&self, kind: &str) -> bool {
        self.on(Canvas::Sheet, sheet_word(kind))
    }

    pub fn is_all(&self, c: Canvas) -> bool {
        self.off(c).is_empty()
    }

    pub fn set(&mut self, c: Canvas, w: &str, on: bool) {
        let off = match c {
            Canvas::Board => &mut self.board_off,
            Canvas::Sheet => &mut self.sheet_off,
        };
        if on {
            off.remove(w);
        } else if c.words().contains(&w) {
            off.insert(w.to_owned());
        }
    }

    /// All on, or all off.
    pub fn all(&mut self, c: Canvas, on: bool) {
        for w in c.words() {
            self.set(c, w, on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_kind_is_on_until_one_is_turned_off() {
        let mut f = Filter::default();
        assert!(f.board("via") && f.sheet("component") && f.sheet("pin"));
        assert!(f.is_all(Canvas::Board) && f.is_all(Canvas::Sheet));
        f.set(Canvas::Board, "via", false);
        assert!(!f.board("via") && f.board("track"));
        assert_eq!(
            f.to_json(),
            json!({"board": ["part", "pad", "track", "pour", "hole", "drawing", "keepout", "outline"]})
        );
        assert_eq!(Filter::from_json(&f.to_json()), f);
        f.all(Canvas::Board, true);
        assert_eq!(f.to_json(), json!({}));
    }

    #[test]
    fn a_sheet_s_owner_kinds_read_as_the_query_s_words() {
        let mut f = Filter::default();
        f.set(Canvas::Sheet, "part", false);
        f.set(Canvas::Sheet, "wire", false);
        f.set(Canvas::Sheet, "sheet", false);
        assert!(!f.sheet("component") && !f.sheet("net") && !f.sheet("instance"));
        assert!(f.sheet("label") && f.sheet("pin"));
        // A kind the filter doesn't name is always picked.
        assert!(f.sheet("ghost") && f.board("something new"));
        assert_eq!(
            Filter::from_json(&json!({"sheet": "nonsense"})),
            Filter::default()
        );
    }
}
