//! The parts a board document draws (ryueda 20.E, design 1357 phase 8):
//! each placement joined to its design occurrence, in designator order.

use crate::error::Result;

/// One placed part as an assembly view and the BOM and DNP tables read
/// it: its designator, value, side, place and turn, whether it is DNP,
/// its outline's owner key in `BoardShapes.layers`, and its pin-1 and
/// polarity marks.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// `s1/u1`.
    pub occurrence: String,
    /// The designator, else the occurrence.
    pub label: String,
    pub value: Option<String>,
    pub bottom: bool,
    pub at: [i64; 2],
    pub rotation_mdeg: i64,
    pub dnp: bool,
    /// `"<board>:<label>"`: the owner its graphics carry in
    /// `BoardShapes.layers`.
    pub owner: String,
    pub marks: super::marks::Marks,
}

/// The board's placed parts.
pub fn of(p: &crate::project::Project, board: &crate::id::Id) -> Result<Vec<Part>> {
    let b = crate::board::cmd::find(p, board.as_str())?;
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let (_, occs) = crate::board::occ::occurrences(p, &file.design)?;
    of_occurrences(p, board, &occs)
}

/// [`of`] over the design's occurrences, flattened once by the caller.
pub fn of_occurrences(
    p: &crate::project::Project,
    board: &crate::id::Id,
    occs: &[crate::board::occ::Occ<'_>],
) -> Result<Vec<Part>> {
    let b = crate::board::cmd::find(p, board.as_str())?;
    let mut out: Vec<Part> = occs
        .iter()
        .filter_map(|o| {
            let pl = b.placements.get(&o.reference)?.item.as_ref().ok()?;
            let label = o.label().to_owned();
            Some(Part {
                occurrence: o.reference.clone(),
                owner: format!("{}:{label}", b.id),
                label,
                value: o.value.clone(),
                bottom: !pl.side.is_top(),
                at: pl.at,
                rotation_mdeg: pl.rotation_mdeg,
                dnp: o.dnp,
                marks: Default::default(),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        crate::pdm::bom::designator_key(&a.label)
            .cmp(&crate::pdm::bom::designator_key(&b.label))
            .then_with(|| a.occurrence.cmp(&b.occurrence))
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boards_parts_are_its_placements_with_their_occurrences() {
        let (_dir, p, board) = crate::board::shapes::tests::placed();
        let parts = of(&p, &board).unwrap();
        assert!(!parts.is_empty());
        // In designator order, each owner the board's and its label.
        let keys: Vec<_> = parts
            .iter()
            .map(|p| crate::pdm::bom::designator_key(&p.label))
            .collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);
        for part in &parts {
            assert_eq!(part.owner, format!("{board}:{}", part.label));
        }
    }
}
