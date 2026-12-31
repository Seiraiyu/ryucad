//! What a panel's row under the pointer lights up in the model (design
//! 1835, Lighting up parts from a panel): one list for every tile, given
//! to [`Model::lit`]. A tile calls [`Workspace::panel_hover`] in each
//! frame a row of its is pointed at; at the frame's end
//! [`Workspace::settle_hover`] hands the model the list, the same one
//! while the same row stays pointed at, and none once no tile called, so
//! nothing stays lit when a tab is hidden. Only this window sees it.

use crate::core::model::Model;
use crate::core::workspace::Workspace;
use std::sync::Arc;

/// What is pointed at: the tile, the row, and the counters of what the
/// row's references are worked out from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    tile: &'static str,
    row: String,
    rev: u64,
    model: u64,
}

/// The row pointed at in the last frame, and in this one so far.
#[derive(Clone, Debug, Default)]
pub struct PanelHover {
    lit: Option<Key>,
    now: Option<(Key, Option<Vec<String>>)>,
    /// How many times a row's references were worked out.
    pub built: u64,
}

impl Workspace {
    /// A row of `tile` is pointed at: what it stands for lights up,
    /// `refs`' instances, faces, edges or vertices.
    pub fn panel_hover(
        &mut self,
        tile: &'static str,
        row: impl Into<String>,
        rev: u64,
        refs: impl Fn() -> Vec<String>,
    ) {
        self.hover.point(&self.model, tile, row, rev, refs);
    }

    /// The end of a frame: the model's lit list is what a tile asked for,
    /// in `colour`. True when it changed, so another frame shows it.
    pub fn settle_hover(&mut self, colour: [f32; 3]) -> bool {
        self.hover.settle(&mut self.model, colour)
    }
}

impl PanelHover {
    /// [`Workspace::panel_hover`], for a tile holding the workspace's
    /// form. `refs` is called only when the tile, the row, `rev` or the
    /// model is another; debug builds call it each time and compare.
    pub fn point(
        &mut self,
        model: &Model,
        tile: &'static str,
        row: impl Into<String>,
        rev: u64,
        refs: impl Fn() -> Vec<String>,
    ) {
        let key = Key {
            tile,
            row: row.into(),
            rev,
            model: model.generation,
        };
        let kept = self.lit.as_ref() == Some(&key);
        if kept && cfg!(debug_assertions) {
            assert!(
                is_lit(model, &refs()),
                "{key:?} lights up something else with no new counter"
            );
        }
        let list = (!kept).then(refs);
        self.built += u64::from(!kept);
        self.now = Some((key, list));
    }

    fn settle(&mut self, model: &mut Model, colour: [f32; 3]) -> bool {
        let Some((key, list)) = self.now.take() else {
            if self.lit.take().is_none() {
                return false;
            }
            model.lit = Arc::default();
            return true;
        };
        self.lit = Some(key);
        match list {
            // The same row, or another that lights up the same: the list
            // stays, so nothing is painted again.
            Some(l) if !is_lit(model, &l) => {
                model.lit = Arc::new(l.into_iter().map(|r| (r, colour)).collect());
                true
            }
            _ => false,
        }
    }
}

fn is_lit(m: &Model, refs: &[String]) -> bool {
    m.lit.iter().map(|(r, _)| r).eq(refs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLUE: [f32; 3] = [0.5, 0.8, 1.0];

    #[test]
    fn a_row_stays_lit_while_pointed_at_and_no_longer() {
        let (mut h, mut m) = (PanelHover::default(), Model::default());
        let step = || vec!["rig/b1".to_owned(), "rig/b2".to_owned()];
        h.point(&m, "explode", "0", 1, step);
        assert!(h.settle(&mut m, BLUE), "another frame shows it");
        let list = Arc::clone(&m.lit);
        assert_eq!(list[1], ("rig/b2".to_owned(), BLUE));
        // Kept, with another tile on screen whose rows aren't pointed at.
        for _ in 0..10 {
            h.point(&m, "explode", "0", 1, step);
            assert!(!h.settle(&mut m, BLUE));
        }
        assert!(Arc::ptr_eq(&m.lit, &list));
        assert_eq!(h.built, 1);
        // Data read again to the same: worked out once, the list kept.
        h.point(&m, "explode", "0", 2, step);
        assert!(!h.settle(&mut m, BLUE));
        assert!(Arc::ptr_eq(&m.lit, &list) && h.built == 2);
        // Another row, then none.
        h.point(&m, "explode", "1", 2, || vec!["rig/lid".to_owned()]);
        assert!(h.settle(&mut m, BLUE));
        assert_eq!(m.lit.len(), 1);
        assert!(h.settle(&mut m, BLUE));
        assert!(m.lit.is_empty());
        assert!(!h.settle(&mut m, BLUE), "nothing more to draw");
    }

    #[test]
    fn a_list_no_panel_asked_for_is_left_alone() {
        let (mut h, mut m) = (PanelHover::default(), Model::default());
        m.lit = Arc::new(vec![("rig/b1".to_owned(), BLUE)]);
        assert!(!h.settle(&mut m, BLUE));
        assert_eq!(m.lit.len(), 1);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "with no new counter")]
    fn data_changed_without_its_counter_fails() {
        let (mut h, mut m) = (PanelHover::default(), Model::default());
        h.point(&m, "explode", "0", 1, || vec!["rig/b1".to_owned()]);
        h.settle(&mut m, BLUE);
        h.point(&m, "explode", "0", 1, || vec!["rig/b2".to_owned()]);
    }
}
