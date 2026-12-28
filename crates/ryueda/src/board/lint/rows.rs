//! Rows of passives, and how alike a kind's parts are turned (ryueda
//! 16.H): what the placement rules on alignment judge. Whole-board rules,
//! made again on every check, so each is a sort or a bucketed pass.

use std::collections::BTreeMap;

/// A placed part as these rules read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Part<'a> {
    /// Its label (its designator).
    pub label: &'a str,
    pub at: [i64; 2],
    pub rotation_mdeg: i64,
    pub bottom: bool,
    /// It has a marked pad (pin 1, a cathode, a plus): half a turn
    /// matters.
    pub marked: bool,
}

/// A part's designator's letters: `R` of `R12`.
pub(crate) fn prefix(refdes: &str) -> &str {
    let end = refdes
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(refdes.len());
    &refdes[..end]
}

/// Whether a designator is a passive's: R, C, L, D or FB.
pub(crate) fn passive(refdes: &str) -> bool {
    use crate::standards::Class;
    let p = prefix(refdes);
    p.eq_ignore_ascii_case("FB")
        || matches!(
            Class::infer(p),
            Some(Class::Resistor | Class::Capacitor | Class::Inductor | Class::Diode)
        )
}

/// A row: its members (indices, in order along it) and the axis across it
/// (0 for a column, whose parts share x; 1 for a row, sharing y).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub parts: Vec<usize>,
    pub across: usize,
}

/// The rows of `parts`: chains of three or more on one side, each member
/// within `tolerance` across and `gap` along of another. Longest first,
/// then by axis and first member, so a part in two rows is judged in its
/// longer one.
pub(crate) fn rows(parts: &[Part], tolerance: i64, gap: i64) -> Vec<Row> {
    let (mut out, columns) = rayon::join(
        || chains(parts, tolerance, gap, 1),
        || chains(parts, tolerance, gap, 0),
    );
    out.extend(columns);
    out.sort_by_key(|r| std::cmp::Reverse(r.parts.len()));
    out
}

/// The rows along one axis, by first member.
fn chains(parts: &[Part], tolerance: i64, gap: i64, across: usize) -> Vec<Row> {
    let along = 1 - across;
    let (tc, ta) = (tolerance.max(1), gap.max(1));
    // Each part's cell, in order: a cell's parts are one stretch of it.
    let mut cells: Vec<((bool, i64, i64), usize)> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (c, a) = (p.at[across].div_euclid(tc), p.at[along].div_euclid(ta));
            ((p.bottom, c, a), i)
        })
        .collect();
    cells.sort_unstable();
    let mut root: Vec<usize> = (0..parts.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    // Each pair is met once, from its earlier cell: the rest of its own and
    // the next along, then the three next across, whose start only moves on.
    let mut next = 0;
    for (k, &((b, c, a), i)) in cells.iter().enumerate() {
        let near = cells[k + 1..]
            .iter()
            .take_while(|x| x.0 <= (b, c, a + 1))
            .map(|x| x.1);
        while next < cells.len() && cells[next].0 < (b, c + 1, a - 1) {
            next += 1;
        }
        let beside = cells[next..]
            .iter()
            .take_while(|x| x.0 <= (b, c + 1, a + 1))
            .map(|x| x.1);
        let p = parts[i];
        for j in near.chain(beside) {
            let q = parts[j];
            if (p.at[across] - q.at[across]).abs() <= tolerance
                && (p.at[along] - q.at[along]).abs() <= gap
            {
                let (x, y) = (find(&mut root, i), find(&mut root, j));
                root[x.max(y)] = x.min(y);
            }
        }
    }
    let mut of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..parts.len() {
        of.entry(find(&mut root, i)).or_default().push(i);
    }
    of.into_values()
        .filter(|c| c.len() >= 3)
        .map(|mut c| {
            c.sort_by_key(|&i| {
                let at = parts[i].at;
                (at[along], at[across], i)
            });
            Row { parts: c, across }
        })
        .collect()
}

/// The commonest of `of`, the least on a tie.
fn most<T: Ord + Clone>(of: impl IntoIterator<Item = T>) -> Option<T> {
    let mut n: BTreeMap<T, usize> = BTreeMap::new();
    for x in of {
        *n.entry(x).or_default() += 1;
    }
    // `max_by_key` keeps the last of equals: reversed, the least.
    n.into_iter().rev().max_by_key(|x| x.1).map(|x| x.0)
}

/// Each of `row`'s members turned unlike the row's most common rotation:
/// its rotation and the row's, half a turn apart alike for a part without
/// a mark.
pub(crate) fn turned(parts: &[Part], row: &Row) -> Vec<(usize, i64, i64)> {
    let half = |r: i64| r.rem_euclid(180_000);
    let full = |r: i64| r.rem_euclid(360_000);
    // Most rows are all one way: nothing to count.
    let first = full(parts[row.parts[0]].rotation_mdeg);
    if row
        .parts
        .iter()
        .all(|&i| full(parts[i].rotation_mdeg) == first)
    {
        return Vec::new();
    }
    let Some(line) = most(row.parts.iter().map(|&i| half(parts[i].rotation_mdeg))) else {
        return Vec::new();
    };
    // Which way round the marked ones on the row's line are, most of them.
    let way = most(
        row.parts
            .iter()
            .filter(|&&i| parts[i].marked && half(parts[i].rotation_mdeg) == line)
            .map(|&i| full(parts[i].rotation_mdeg)),
    );
    row.parts
        .iter()
        .filter_map(|&i| {
            let r = parts[i].rotation_mdeg;
            if half(r) != line {
                Some((i, full(r), line))
            } else {
                way.filter(|w| parts[i].marked && full(r) != *w)
                    .map(|w| (i, full(r), w))
            }
        })
        .collect()
}

/// Each of `row`'s members off its median line by more than `grid` and
/// no more than `tolerance`: how far.
pub(crate) fn off_line(parts: &[Part], row: &Row, grid: i64, tolerance: i64) -> Vec<(usize, i64)> {
    let mut c: Vec<i64> = row.parts.iter().map(|&i| parts[i].at[row.across]).collect();
    // Most rows lie within the grid of each other: none is off any line.
    if let (Some(lo), Some(hi)) = (c.iter().min(), c.iter().max())
        && hi - lo <= grid
    {
        return Vec::new();
    }
    c.sort_unstable();
    let line = c[(c.len() - 1) / 2];
    row.parts
        .iter()
        .map(|&i| (i, (parts[i].at[row.across] - line).abs()))
        .filter(|(_, off)| *off > grid && *off <= tolerance)
        .collect()
}

/// How far `at` is off a `grid`, the larger axis.
pub(crate) fn off_grid(at: [i64; 2], grid: i64) -> i64 {
    let g = grid.max(1);
    at.iter()
        .map(|v| {
            let r = v.rem_euclid(g);
            r.min(g - r)
        })
        .max()
        .unwrap_or(0)
}

/// Where a marked pad lies from its part's origin on the board: `left`,
/// `top_left`, …, `centre`.
pub(crate) fn quadrant(origin: [i64; 2], pad: [i64; 2]) -> &'static str {
    match ((pad[0] - origin[0]).signum(), (pad[1] - origin[1]).signum()) {
        (-1, -1) => "bottom_left",
        (-1, 0) => "left",
        (-1, _) => "top_left",
        (0, -1) => "bottom",
        (0, 0) => "centre",
        (0, _) => "top",
        (_, -1) => "bottom_right",
        (_, 0) => "right",
        _ => "top_right",
    }
}

/// Of one footprint's parts on one side, those whose marked pad lies
/// elsewhere than most: each one's index and the most common place.
pub(crate) fn unlike(quadrants: &[&'static str]) -> Vec<(usize, &'static str)> {
    let Some(m) = most(quadrants.iter().copied()) else {
        return Vec::new();
    };
    quadrants
        .iter()
        .enumerate()
        .filter(|(_, q)| **q != m)
        .map(|(i, _)| (i, m))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const UM: i64 = 1000;

    fn part(label: &str, x: i64, y: i64, deg: i64) -> Part<'_> {
        Part {
            label,
            at: [x * UM, y * UM],
            rotation_mdeg: deg * 1000,
            bottom: false,
            marked: false,
        }
    }

    fn row3(y3: i64, deg3: i64) -> Vec<Part<'static>> {
        vec![
            part("R1", 0, 0, 0),
            part("R2", 2000, 0, 0),
            part("R3", 4000, y3, deg3),
        ]
    }

    #[test]
    fn passives_by_designator() {
        for r in ["R1", "C22", "L3", "D4", "FB1", "RN2"] {
            assert!(passive(r), "{r}");
        }
        for r in ["U1", "J1", "LED1", "TP3", "Q1", "1"] {
            assert!(!passive(r), "{r}");
        }
    }

    #[test]
    fn rows_are_the_pairs_chained() {
        // Every pair asked, against the cells: seeded parts, crowded and
        // spread, on both sides of zero.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |n: i64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as i64
        };
        let mut found = 0;
        for round in 0..60 {
            let (wide, tolerance, gap) = (2_000 + 400 * round, 1 + next(500), 1 + next(5000));
            let parts: Vec<Part> = (0..60)
                .map(|_| Part {
                    bottom: next(4) == 0,
                    ..part("R1", next(wide) - wide / 2, next(wide) - wide / 2, 0)
                })
                .collect();
            let mut want = Vec::new();
            for across in [1, 0] {
                let mut of: Vec<usize> = (0..parts.len()).collect();
                for i in 0..parts.len() {
                    for j in 0..i {
                        let (p, q) = (&parts[i], &parts[j]);
                        if p.bottom == q.bottom
                            && (p.at[across] - q.at[across]).abs() <= tolerance * UM
                            && (p.at[1 - across] - q.at[1 - across]).abs() <= gap * UM
                        {
                            let (x, y) = (of[i].min(of[j]), of[i].max(of[j]));
                            of.iter_mut().filter(|o| **o == y).for_each(|o| *o = x);
                        }
                    }
                }
                for first in 0..parts.len() {
                    let mut row: Vec<usize> =
                        (0..parts.len()).filter(|&i| of[i] == first).collect();
                    if row.len() >= 3 {
                        row.sort_by_key(|&i| (parts[i].at[1 - across], parts[i].at[across], i));
                        want.push(Row { parts: row, across });
                    }
                }
            }
            want.sort_by_key(|r| std::cmp::Reverse(r.parts.len()));
            found += want.len();
            assert_eq!(
                rows(&parts, tolerance * UM, gap * UM),
                want,
                "round {round}"
            );
        }
        assert!(found > 60, "{found} rows");
    }

    #[test]
    fn rows_are_three_within_the_tolerance_and_the_gap() {
        let one = |p: &[Part]| rows(p, 500 * UM, 5000 * UM);
        assert_eq!(
            one(&row3(500, 0)),
            [Row {
                parts: vec![0, 1, 2],
                across: 1
            }]
        );
        let mut p = row3(500, 0);
        p[2].at[1] += 1;
        assert!(one(&p).is_empty(), "a nanometre past the tolerance");
        let mut p = row3(0, 0);
        p[2].at[0] = 7000 * UM;
        assert_eq!(one(&p).len(), 1, "at the gap");
        p[2].at[0] += 1;
        assert!(one(&p).is_empty(), "a nanometre past the gap");
        let mut p = row3(0, 0);
        p[1].bottom = true;
        assert!(one(&p).is_empty(), "one side");
        // A column, and across the buckets' edge at zero.
        let p: Vec<Part> = (0..3).map(|i| part("C", -1, i * 2000 - 3000, 0)).collect();
        assert_eq!((one(&p).len(), one(&p)[0].across), (1, 0));
    }

    #[test]
    fn a_part_turned_unlike_its_row() {
        let t = |p: &[Part]| turned(p, &rows(p, 500 * UM, 5000 * UM)[0]);
        assert!(t(&row3(0, 0)).is_empty());
        assert_eq!(t(&row3(0, 90)), [(2, 90_000, 0)]);
        assert!(t(&row3(0, 180)).is_empty(), "unmarked: half a turn alike");
        let mut p = row3(0, 180);
        p.iter_mut().for_each(|x| x.marked = true);
        assert_eq!(t(&p), [(2, 180_000, 0)]);
        // An unmarked part the other way round says nothing of the marked.
        let mut p = row3(0, 180);
        p[2].marked = true;
        assert!(t(&p).is_empty());
    }

    #[test]
    fn a_part_out_of_its_rows_line() {
        let o = |p: &[Part]| {
            rows(p, 500 * UM, 5000 * UM)
                .first()
                .map(|r| off_line(p, r, 100 * UM, 500 * UM))
                .unwrap_or_default()
        };
        assert_eq!(o(&row3(200, 0)), [(2, 200 * UM)]);
        assert!(o(&row3(100, 0)).is_empty(), "at the grid");
        let mut p = row3(100, 0);
        p[2].at[1] += 1;
        assert_eq!(o(&p), [(2, 100 * UM + 1)]);
        assert!(o(&row3(600, 0)).is_empty(), "no longer in the row");
    }

    #[test]
    fn off_the_grid_either_way() {
        let g = 100 * UM;
        assert_eq!(off_grid([300 * UM, -200 * UM], g), 0);
        assert_eq!(off_grid([350 * UM, 0], g), 50 * UM);
        assert_eq!(off_grid([0, -1], g), 1);
        assert_eq!(off_grid([1, 99_990], g), 10);
    }

    #[test]
    fn a_part_turned_against_its_kind() {
        let q = |p| quadrant([0, 0], p);
        let (l, r) = (q([-5, 0]), q([5, 0]));
        assert_eq!(
            (l, r, q([1, 1]), q([0, -1])),
            ("left", "right", "top_right", "bottom")
        );
        assert_eq!(unlike(&[l, r]).len(), 1);
        assert_eq!(unlike(&[r, l, r]), [(1, "right")]);
        assert!(unlike(&[l, l]).is_empty());
        assert!(unlike(&[]).is_empty());
    }
}
