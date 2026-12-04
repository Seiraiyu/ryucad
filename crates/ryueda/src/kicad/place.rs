//! Where a placed symbol's points land. KiCad turns a symbol by its angle
//! (counterclockwise) and then mirrors it: in ryueda's y-up frame a symbol
//! point `p` lands at `at + M·p`, `M = Mirror · Rotate(angle)`, `(mirror
//! y)` negating x and `(mirror x)` negating y. Checked against KiCad's own
//! files: on the committed reference schematics every pin so placed ends
//! on a wire, label or another pin (Mitayi-Pico-D1: 268 of 268), and no
//! other order does as well.

use super::sch::{Mirror, Point};

pub type Matrix = [[i64; 2]; 2];

/// The transform from a symbol's frame to its sheet's (rows), y up.
pub fn matrix(angle: u16, mirror: Mirror) -> Matrix {
    let r: Matrix = match angle % 360 {
        90 => [[0, -1], [1, 0]],
        180 => [[-1, 0], [0, -1]],
        270 => [[0, 1], [-1, 0]],
        _ => [[1, 0], [0, 1]],
    };
    match mirror {
        Mirror::None => r,
        Mirror::X => [r[0], [-r[1][0], -r[1][1]]],
        Mirror::Y => [[-r[0][0], -r[0][1]], r[1]],
    }
}

/// `p` in the symbol's frame, placed at `at` by `m`.
pub fn pin_at(at: Point, m: Matrix, p: Point) -> Point {
    [
        at[0] + m[0][0] * p[0] + m[0][1] * p[1],
        at[1] + m[1][0] * p[0] + m[1][1] * p[1],
    ]
}

/// Column `i` of `m`.
pub fn col(m: Matrix, i: usize) -> Point {
    [m[0][i], m[1][i]]
}

/// The ryusch place (degrees counterclockwise, mirrored first) that turns
/// as `m` does.
pub fn ryusch_place(m: Matrix) -> (u16, bool) {
    for mirror in [false, true] {
        for rot in [0u16, 90, 180, 270] {
            let p = ryusch::geom::Place::new([0, 0], rot, mirror);
            if p.turn([1, 0]) == col(m, 0) && p.turn([0, 1]) == col(m, 1) {
                return (rot, mirror);
            }
        }
    }
    unreachable!("every quarter turn and mirror is one of the eight")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_for_every_orientation() {
        assert_eq!(matrix(0, Mirror::None), [[1, 0], [0, 1]]);
        assert_eq!(matrix(90, Mirror::None), [[0, -1], [1, 0]]);
        assert_eq!(matrix(0, Mirror::Y), [[-1, 0], [0, 1]]);
        assert_eq!(matrix(90, Mirror::X), [[0, -1], [-1, 0]]);
    }

    #[test]
    fn a_pin_lands_where_the_sheet_draws_it() {
        // Device:R's pin 1 at (0, 3.81) mm, the symbol at (50.8, -50.8)
        // turned 90°.
        assert_eq!(
            pin_at(
                [50_800_000, -50_800_000],
                matrix(90, Mirror::None),
                [0, 3_810_000]
            ),
            [46_990_000, -50_800_000]
        );
    }

    #[test]
    fn ryusch_places_give_the_same_matrix() {
        for a in [0, 90, 180, 270] {
            for m in [Mirror::None, Mirror::X, Mirror::Y] {
                let (rot, mir) = ryusch_place(matrix(a, m));
                let p = ryusch::geom::Place::new([0, 0], rot, mir);
                assert_eq!(p.turn([1, 0]), col(matrix(a, m), 0), "{a} {m:?}");
                assert_eq!(p.turn([0, 1]), col(matrix(a, m), 1), "{a} {m:?}");
            }
        }
    }
}
