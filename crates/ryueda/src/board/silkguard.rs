//! The silk a via would print under (ryueda 23.D, #1764): each outer
//! side's silk with its `silk_to_via` need, as `drc::silk_over` judges a
//! tented via. Via site searches rank by it; nothing refuses by it.

use super::drc::{SilkItem, near_rule, silk_items};
use super::rules::{Rules, ViaMask};
use super::shapes::BoardShapes;
use ryu_board::geom::Point;
use ryu_copper::measure::{Body, BodyOptions, Verdict};

/// What a via would sit under: the silk's owner, and whether it is a
/// designator (which `board place --ref-at` moves).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub owner: String,
    pub designator: bool,
}

/// One side's silk: owner, whether a designator, body and the need a via
/// keeps from it.
type Side = Vec<(String, bool, Body, i64)>;

/// The board's silk as a via of one net sees it.
pub(crate) struct SilkGuard {
    n: usize,
    sides: [Side; 2],
}

impl SilkGuard {
    /// The silk `net`'s vias would be judged against: none when they
    /// aren't tented, as DRC judges only tented vias.
    pub(crate) fn new(s: &BoardShapes, rules: &Rules, net: &str) -> SilkGuard {
        let n = s.n();
        let mut sides: [Side; 2] = [Vec::new(), Vec::new()];
        let mut via = rules.subject_net(Some(net));
        via.kind = Some(crate::query::Kind::Via);
        if rules.via_mask_of(&via).0 != ViaMask::Tented {
            return SilkGuard { n, sides };
        }
        let labels = rules.labels();
        let opts = BodyOptions::default();
        for it in silk_items(s) {
            let SilkItem {
                owner,
                side,
                shape,
                designator,
                ..
            } = it;
            let layer = ["silk.top", "silk.bottom"][side];
            let me = rules.subject_part(owner, crate::query::Kind::Silk, layer, &labels);
            let need = rules.silk_to_via_of(&me).value;
            sides[side].push((
                owner.to_owned(),
                designator,
                Body::of_shape(shape, &opts),
                need,
            ));
        }
        SilkGuard { n, sides }
    }

    /// The silk a tented via of `diameter` at `at`, spanning `span`, would
    /// sit under or nearer than its rule to, on an outer side it reaches;
    /// a designator before other silk.
    pub(crate) fn under(&self, at: Point, diameter: i64, span: (usize, usize)) -> Option<Hit> {
        let disc = Body::stroke(at, at, diameter);
        let mut hit: Option<Hit> = None;
        for (side, reached) in [(0usize, span.0 == 0), (1, span.1 + 1 == self.n)] {
            if !reached {
                continue;
            }
            for (owner, designator, b, need) in &self.sides[side] {
                if near_rule(&disc, b, *need) == Verdict::No {
                    continue;
                }
                if *designator {
                    return Some(Hit {
                        owner: owner.clone(),
                        designator: true,
                    });
                }
                hit.get_or_insert(Hit {
                    owner: owner.clone(),
                    designator: false,
                });
            }
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_via_under_a_designator_is_under_silk_and_one_far_off_is_not() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let s = &check.shapes;
        let g = SilkGuard::new(s, &check.rules, "nope");
        let d = s.designators.first().expect("a designator");
        let c = d.shape.bounds().unwrap();
        let n = s.n();
        // Across the designator's middle: some probe lies on a stroke.
        let y = (c.min.y + c.max.y) / 2;
        let hits: Vec<Hit> = (c.min.x..=c.max.x)
            .step_by(100_000)
            .filter_map(|x| g.under(Point::new(x, y), 300_000, (0, n - 1)))
            .collect();
        assert!(!hits.is_empty(), "nothing under silk across {c:?}");
        assert!(
            hits.iter().any(|h| h.designator && h.owner == d.owner),
            "{hits:?}"
        );
        assert!(
            g.under(Point::new(-50_000_000, -50_000_000), 600_000, (0, n - 1))
                .is_none()
        );
    }
}
