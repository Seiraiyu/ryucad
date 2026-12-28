//! A source's drawing as the formatter's starting layout: each part where
//! the source drew it, snapped to the grid, on the source's paper (pinned,
//! so the engine doesn't fit it again). Parts there that break a hard rule
//! (an overlap where symbols are drawn differently, a place off the
//! drawing area) are left out of the seed for the engine to place, and
//! named. The engine then lays the block out over the seed as after any
//! edit: what it keeps stays where the source drew it.

use super::model::{Drawing, Key};
use ryusch::engine::SHEET_GAP;
use ryusch::geom::GRID;
use ryusch::input::Block;
use ryusch::layout::{Layout, Placed, Sheet};
use std::collections::BTreeMap;

/// `v` to the nearest grid step, a half step up.
pub fn snap(v: i64) -> i64 {
    let q = v.div_euclid(GRID);
    let r = v.rem_euclid(GRID);
    if 2 * r >= GRID {
        (q + 1) * GRID
    } else {
        q * GRID
    }
}

/// The seed layout of a block from its drawing: `keys` gives each drawn
/// part's layout key. Returns the layout, the parts left out (by layout
/// key, each with the first hard rule its drawn place broke and that
/// rule's message) and how many
/// places snapped.
/// A part whose source place a hard rule of the schematic refuses.
pub struct Left {
    /// Its key.
    pub part: String,
    pub rule: &'static str,
    /// The rule's own words, naming parts by key.
    pub why: String,
    /// The parts it names, by key.
    pub refs: Vec<String>,
}

pub fn layout(
    block: &Block,
    d: &Drawing,
    keys: &BTreeMap<(Key, Option<u32>), String>,
) -> (Layout, Vec<Left>, usize) {
    let mut l = Layout::default();
    // Side by side as the engine puts a block's sheets
    // (`ryusch::engine::SHEET_GAP` between each drawing area and the next).
    let mut x = 0;
    for (i, (name, paper)) in d.sheets.iter().enumerate() {
        let mut s = Sheet::new(name.clone(), [x, 0]);
        s.size = Some(paper.clone());
        s.pinned = true;
        x += block.area_of(&s)[0] + SHEET_GAP;
        l.sheets.insert(format!("s{}", i + 1), s);
    }
    let mut snapped = 0;
    for (k, drawn) in &d.parts {
        let Some(key) = keys.get(k) else { continue };
        let at = [snap(drawn.at[0]), snap(drawn.at[1])];
        if at != drawn.at {
            snapped += 1;
        }
        let (rotation, mirror) = crate::kicad::place::ryusch_place(drawn.matrix);
        l.placed.insert(
            key.clone(),
            Placed {
                sheet: format!("s{}", drawn.sheet + 1),
                at,
                rotation,
                mirror,
                held: false,
            },
        );
    }
    let mut out: BTreeMap<String, Left> = BTreeMap::new();
    loop {
        let broken: Vec<Left> = ryusch::rules::check(block, &l)
            .into_iter()
            .filter(|v| !matches!(v.rule, "connected" | "label_text"))
            .flat_map(|v| {
                let refs = v.refs.clone();
                v.refs.into_iter().map(move |part| Left {
                    part,
                    rule: v.rule,
                    why: v.message.clone(),
                    refs: refs.clone(),
                })
            })
            .filter(|x| l.placed.contains_key(&x.part))
            .collect();
        if broken.is_empty() {
            break;
        }
        for x in broken {
            if l.placed.remove(&x.part).is_some() {
                out.entry(x.part.clone()).or_insert(x);
            }
        }
    }
    (l, out.into_values().collect(), snapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_snap_to_the_nearest_grid_step() {
        assert_eq!(snap(0), 0);
        assert_eq!(snap(GRID / 2), GRID);
        assert_eq!(snap(GRID / 2 - 1), 0);
        assert_eq!(snap(-GRID / 2), 0);
        assert_eq!(snap(-GRID / 2 - 1), -GRID);
        assert_eq!(snap(3 * GRID + 7), 3 * GRID);
    }
}
