//! The frontier walk (design 399): which pieces are the result, decided
//! by counting. From the seeds, every edge a kept piece uses must be used
//! by exactly one other kept piece the other way round; an edge with
//! none brings in the one piece of another face that uses it the other
//! way. Edges the input had come first, and an edge whose partner may yet
//! be reached is deferred while anything else is forced, so a face's own
//! other piece is found before a stranger is pulled in.

use crate::topo::Sense;
use crate::work::Meter;
use std::collections::{BTreeMap, BTreeSet};

/// The pieces as the walk sees them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Arrangement {
    /// Each piece's face (any index) and the edges its loops use, with
    /// the sense each runs them.
    pub(crate) pieces: Vec<(usize, Vec<(usize, Sense)>)>,
    /// Edges that are a working face's clipped side.
    pub(crate) clipped: BTreeSet<usize>,
    /// Edges the input had laminar: one kept use is all they take.
    pub(crate) laminar: BTreeSet<usize>,
    /// Edges that are pieces of the input's own edges: settled first.
    pub(crate) old: BTreeSet<usize>,
}

/// Why the walk couldn't close, at a piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WalkError {
    /// No piece of another face takes one of this piece's edges back.
    Open { piece: usize },
    /// Two could, or a third would use an edge.
    Ambiguous { piece: usize },
    /// The piece reaches a working face's clipped side.
    Clipped { piece: usize },
    /// The meter stopped.
    Halted { piece: usize },
}

fn flip(s: Sense) -> Sense {
    match s {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    }
}

/// How many choices the search tries in all before it calls the
/// arrangement ambiguous.
pub(crate) const CHOICES: usize = 4096;

/// A state of the search: each piece's verdict, the pieces to drain and
/// the arcs waiting for a partner.
#[derive(Clone)]
struct State {
    kept: Vec<Option<bool>>,
    queue: Vec<usize>,
    pending: BTreeSet<(bool, usize, bool, usize)>,
}

/// The sense piece `q` uses an arc of sense `s` with, as kept.
fn as_kept(s: Sense, reversed: bool) -> Sense {
    if reversed { flip(s) } else { s }
}

/// The pieces kept, and which reversed, from `seeds` (kept as they are):
/// the one closure where every edge a kept piece uses is used by exactly
/// one other kept piece the other way (a laminar edge by none), and no
/// kept piece uses a clipped edge. Forced partners are taken as they come;
/// where an edge's partner isn't forced, the piece's own face's piece
/// across it (the face running on across a line another surface cut),
/// then each piece of another face that uses it the other way, then each
/// that uses it the same way (kept reversed), is tried in piece order, and
/// the search goes on from each. Reversed pieces are tried only when no
/// closure keeps every piece as it is. One closure is the answer; two are
/// `Ambiguous`, as is a search past [`CHOICES`] tries; none gives the
/// first failure met. A unit is charged
/// per piece drained and per choice.
pub(crate) fn walk(
    arr: &Arrangement,
    seeds: &[usize],
    m: &Meter,
) -> Result<Vec<Option<bool>>, WalkError> {
    let mut users: BTreeMap<(usize, bool), Vec<usize>> = BTreeMap::new();
    for (i, (_, arcs)) in arr.pieces.iter().enumerate() {
        for &(g, s) in arcs {
            users.entry((g, s == Sense::Forward)).or_default().push(i);
        }
    }
    let mut state = State {
        kept: vec![None; arr.pieces.len()],
        queue: Vec::new(),
        pending: BTreeSet::new(),
    };
    for &s in seeds {
        if state.kept[s].is_none() {
            state.kept[s] = Some(false);
            state.queue.push(s);
        }
    }
    let mut tries = 0usize;
    let mut found: Vec<Vec<Option<bool>>> = Vec::new();
    let mut first: Option<WalkError> = None;
    // Pieces kept reversed only where nothing closes without them.
    search(
        arr,
        &users,
        state.clone(),
        m,
        &mut tries,
        &mut found,
        &mut first,
        false,
    )?;
    if found.is_empty() {
        first = None;
        search(
            arr, &users, state, m, &mut tries, &mut found, &mut first, true,
        )?;
    }
    match found.len() {
        1 => Ok(found.pop().expect("one")),
        0 => Err(first.unwrap_or(WalkError::Open {
            piece: seeds.first().copied().unwrap_or(0),
        })),
        // The first piece two closures disagree on, where the choice lies;
        // the seed past `CHOICES`, whose markers are empty.
        _ => Err(WalkError::Ambiguous {
            piece: (0..arr.pieces.len())
                .find(|&i| match (found[0].get(i), found[1].get(i)) {
                    (Some(a), Some(b)) => a != b,
                    _ => false,
                })
                .unwrap_or_else(|| seeds.first().copied().unwrap_or(0)),
        }),
    }
}

/// The kept pieces that use edge `g` with sense `s` as kept.
fn kept_using(
    users: &BTreeMap<(usize, bool), Vec<usize>>,
    kept: &[Option<bool>],
    g: usize,
    s: Sense,
) -> usize {
    [Sense::Forward, Sense::Reversed]
        .into_iter()
        .flat_map(|raw| {
            users
                .get(&(g, raw == Sense::Forward))
                .into_iter()
                .flatten()
                .map(move |&q| (q, raw))
        })
        .filter(|&(q, raw)| kept[q].is_some_and(|r| as_kept(raw, r) == s))
        .count()
}

/// Where a state stops once nothing in it is forced.
enum Settled {
    /// Every edge the kept pieces use is taken back.
    Closed,
    /// It can't close; why went into `first`.
    Failed,
    /// An arc's partner isn't forced: the pieces to try, in order, each
    /// with whether it is kept reversed.
    Choose(Vec<(usize, bool)>),
}

/// The search from `state`: what is forced, then each choice in turn and
/// all that follows from it before the next; closures go into `found`
/// (two are enough to stop), the first failure into `first`. Only a halt
/// is an error. Pieces are tried kept reversed only with `reverse`.
///
/// A loop over the states with choices left, never a call for each: a
/// choice is made for every piece brought in, some 4,000 deep on a plate
/// of 2,000 holes, which as calls took 1.9 MB of a worker's 2 MiB stack
/// (#2733). A state's last choice takes it rather than a copy, so a run
/// of single choices, the usual one, holds only one.
#[allow(clippy::too_many_arguments)]
fn search(
    arr: &Arrangement,
    users: &BTreeMap<(usize, bool), Vec<usize>>,
    state: State,
    m: &Meter,
    tries: &mut usize,
    found: &mut Vec<Vec<Option<bool>>>,
    first: &mut Option<WalkError>,
    reverse: bool,
) -> Result<(), WalkError> {
    let mut st = state;
    let mut open: Vec<(State, std::vec::IntoIter<(usize, bool)>)> = Vec::new();
    loop {
        match settle(arr, users, &mut st, m, first, reverse)? {
            Settled::Closed => {
                found.push(st.kept);
                if found.len() > 1 {
                    return Ok(());
                }
            }
            Settled::Failed => {}
            Settled::Choose(choices) => open.push((st, choices.into_iter())),
        }
        // The next choice of the innermost state with one left.
        st = loop {
            let Some((state, left)) = open.last_mut() else {
                return Ok(());
            };
            let Some((q, reversed)) = left.next() else {
                open.pop();
                continue;
            };
            *tries += 1;
            if *tries > CHOICES {
                found.push(Vec::new());
                found.push(Vec::new());
                return Ok(());
            }
            m.charge(1).map_err(|_| WalkError::Halted { piece: q })?;
            let mut next = if left.len() == 0 {
                open.pop().expect("the last").0
            } else {
                state.clone()
            };
            next.kept[q] = Some(reversed);
            next.queue.push(q);
            break next;
        };
    }
}

/// Drains `st`, taking forced partners as they come, up to its first
/// waiting arc whose partner isn't forced.
fn settle(
    arr: &Arrangement,
    users: &BTreeMap<(usize, bool), Vec<usize>>,
    st: &mut State,
    m: &Meter,
    first: &mut Option<WalkError>,
    reverse: bool,
) -> Result<Settled, WalkError> {
    let fail = |e: WalkError, first: &mut Option<WalkError>| {
        first.get_or_insert(e);
    };
    loop {
        while let Some(p) = st.queue.pop() {
            m.charge(1).map_err(|_| WalkError::Halted { piece: p })?;
            let r = st.kept[p].expect("queued pieces are kept");
            for &(g, raw) in &arr.pieces[p].1 {
                let s = as_kept(raw, r);
                if arr.clipped.contains(&g) {
                    fail(WalkError::Clipped { piece: p }, first);
                    return Ok(Settled::Failed);
                }
                if kept_using(users, &st.kept, g, s) > 1 {
                    fail(WalkError::Ambiguous { piece: p }, first);
                    return Ok(Settled::Failed);
                }
                if arr.laminar.contains(&g) {
                    continue;
                }
                match kept_using(users, &st.kept, g, flip(s)) {
                    1 => {}
                    0 => {
                        st.pending
                            .insert((!arr.old.contains(&g), g, s == Sense::Forward, p));
                    }
                    _ => {
                        fail(WalkError::Ambiguous { piece: p }, first);
                        return Ok(Settled::Failed);
                    }
                }
            }
        }
        let Some(&arc) = st.pending.iter().next() else {
            return Ok(Settled::Closed);
        };
        st.pending.remove(&arc);
        let (_, g, forward, p) = arc;
        let s = if forward {
            Sense::Forward
        } else {
            Sense::Reversed
        };
        if kept_using(users, &st.kept, g, flip(s)) == 1 {
            continue;
        }
        let face = arr.pieces[p].0;
        // Undecided pieces of other faces: the other way as they are,
        // then the same way kept reversed.
        let mut choices: Vec<(usize, bool)> = Vec::new();
        // The face's own piece across the edge first: a working surface
        // cutting through a face leaves its pieces either side of a line
        // where, in the result, the face may simply run on.
        let rp = st.kept[p].expect("pending pieces are kept");
        let raw = if rp { s } else { flip(s) };
        for &q in users.get(&(g, raw == Sense::Forward)).into_iter().flatten() {
            if st.kept[q].is_none() && arr.pieces[q].0 == face {
                choices.push((q, rp));
            }
        }
        for (raw, reversed) in [(flip(s), false), (s, true)] {
            if reversed && !reverse {
                continue;
            }
            for &q in users.get(&(g, raw == Sense::Forward)).into_iter().flatten() {
                if st.kept[q].is_none() && arr.pieces[q].0 != face {
                    choices.push((q, reversed));
                }
            }
        }
        if choices.is_empty() {
            fail(WalkError::Open { piece: p }, first);
            return Ok(Settled::Failed);
        }
        return Ok(Settled::Choose(choices));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Sense::{Forward as F, Reversed as R};

    fn arrangement(pieces: Vec<(usize, Vec<(usize, Sense)>)>) -> Arrangement {
        Arrangement {
            pieces,
            clipped: BTreeSet::new(),
            laminar: BTreeSet::new(),
            old: BTreeSet::new(),
        }
    }

    /// A cube's six faces, one piece each, every edge used once each way.
    fn cube() -> Arrangement {
        // Edges 0..12; faces: bottom 0, top 1, sides 2..6.
        arrangement(vec![
            (0, vec![(0, F), (1, F), (2, F), (3, F)]),
            (1, vec![(4, F), (5, F), (6, F), (7, F)]),
            (2, vec![(0, R), (9, F), (4, R), (8, R)]),
            (3, vec![(1, R), (10, F), (5, R), (9, R)]),
            (4, vec![(2, R), (11, F), (6, R), (10, R)]),
            (5, vec![(3, R), (8, F), (7, R), (11, R)]),
        ])
    }

    fn free() -> Meter<'static> {
        // unmetered: unit tests of a combinatorial walk.
        Meter::free()
    }

    #[test]
    fn a_cube_closes_from_one_seed() {
        assert_eq!(walk(&cube(), &[0], &free()).unwrap(), vec![Some(false); 6]);
    }

    #[test]
    fn an_edge_no_piece_takes_back_is_open() {
        let mut a = cube();
        a.pieces.pop();
        assert!(matches!(
            walk(&a, &[0], &free()),
            Err(WalkError::Open { .. })
        ));
    }

    #[test]
    fn a_partner_that_closes_nothing_is_passed_over() {
        // A stray piece takes the bottom's edge 0 back too; only the
        // cube's own side closes, so the search keeps the cube.
        let mut a = cube();
        a.pieces.push((6, vec![(0, R)]));
        let mut want = vec![Some(false); 6];
        want.push(None);
        assert_eq!(walk(&a, &[0], &free()).unwrap(), want);
    }

    #[test]
    fn two_partners_are_ambiguous() {
        // A stray piece using edge 0 the bottom's way: a third user.
        let mut a = cube();
        a.pieces.push((6, vec![(0, F)]));
        assert!(matches!(
            walk(&a, &[0, 6], &free()),
            Err(WalkError::Ambiguous { .. })
        ));
    }

    #[test]
    fn a_clipped_side_is_reached() {
        let mut a = cube();
        a.clipped.insert(11);
        assert!(matches!(
            walk(&a, &[0], &free()),
            Err(WalkError::Clipped { .. })
        ));
    }

    #[test]
    fn a_faces_own_other_piece_wins_over_a_stranger_reached_first() {
        // O (face 0) is the seed; A1 and A2 (face 1) share edge 2; X1
        // (face 2) also uses 2 the way A2 does. O reaches A2 by old edge
        // 0 and A1 by old edge 1; deferring new edges means A1's edge 2
        // finds A2 kept, never X1.
        let mut a = arrangement(vec![
            (0, vec![(0, F), (1, F)]),
            (1, vec![(2, F), (1, R)]),
            (1, vec![(2, R), (0, R)]),
            (2, vec![(2, R)]),
        ]);
        a.old = BTreeSet::from([0, 1]);
        assert_eq!(
            walk(&a, &[0], &free()).unwrap(),
            vec![Some(false), Some(false), Some(false), None]
        );
    }

    #[test]
    fn laminar_edges_take_one_use() {
        let mut a = arrangement(vec![(0, vec![(0, F)])]);
        a.laminar.insert(0);
        assert_eq!(walk(&a, &[0], &free()).unwrap(), vec![Some(false)]);
    }
    #[test]
    fn a_wrong_first_choice_is_backed_out_of() {
        // Seed O (face 0) uses edge 0 forward. Candidates the other way:
        // U (face 1), which also uses edge 1 that nothing takes back
        // (Open), and, the same way round, V (face 2), kept reversed,
        // whose edge 2 (reversed with it) W (face 3) closes as it is.
        let a = arrangement(vec![
            (0, vec![(0, F)]),
            (1, vec![(0, R), (1, F)]),
            (2, vec![(0, F), (2, F)]),
            (3, vec![(2, F)]),
        ]);
        assert_eq!(
            walk(&a, &[0], &free()).unwrap(),
            vec![Some(false), None, Some(true), Some(false)]
        );
    }

    #[test]
    fn two_closures_are_ambiguous() {
        // Seed O's edge 0 is taken back by U or by V alone, each closing.
        let a = arrangement(vec![
            (0, vec![(0, F)]),
            (1, vec![(0, R)]),
            (2, vec![(0, R)]),
        ]);
        assert!(matches!(
            walk(&a, &[0], &free()),
            Err(WalkError::Ambiguous { .. })
        ));
    }

    #[test]
    fn no_closure_gives_the_first_failure() {
        let a = arrangement(vec![(0, vec![(0, F)]), (1, vec![(0, R), (1, F)])]);
        assert!(matches!(
            walk(&a, &[0], &free()),
            Err(WalkError::Open { .. })
        ));
    }

    #[test]
    fn the_search_is_bounded() {
        // A chain of 64 edges, each with two candidates that both close
        // until the last: past `CHOICES` tries it is Ambiguous, not slow.
        let mut pieces = vec![(0, vec![(0, F)])];
        for k in 0..64 {
            pieces.push((2 * k + 1, vec![(k, R), (k + 1, F)]));
            pieces.push((2 * k + 2, vec![(k, R), (k + 1, F)]));
        }
        let a = arrangement(pieces);
        assert!(matches!(
            walk(&a, &[0], &free()),
            Err(WalkError::Ambiguous { .. })
        ));
    }

    /// The search as it was written first, a call for every choice: what
    /// the loop must do step for step.
    #[allow(clippy::too_many_arguments)]
    fn search_by_calls(
        arr: &Arrangement,
        users: &BTreeMap<(usize, bool), Vec<usize>>,
        mut st: State,
        m: &Meter,
        tries: &mut usize,
        found: &mut Vec<Vec<Option<bool>>>,
        first: &mut Option<WalkError>,
        reverse: bool,
    ) -> Result<(), WalkError> {
        let fail = |e: WalkError, first: &mut Option<WalkError>| {
            first.get_or_insert(e);
        };
        loop {
            while let Some(p) = st.queue.pop() {
                m.charge(1).map_err(|_| WalkError::Halted { piece: p })?;
                let r = st.kept[p].expect("queued pieces are kept");
                for &(g, raw) in &arr.pieces[p].1 {
                    let s = as_kept(raw, r);
                    if arr.clipped.contains(&g) {
                        fail(WalkError::Clipped { piece: p }, first);
                        return Ok(());
                    }
                    if kept_using(users, &st.kept, g, s) > 1 {
                        fail(WalkError::Ambiguous { piece: p }, first);
                        return Ok(());
                    }
                    if arr.laminar.contains(&g) {
                        continue;
                    }
                    match kept_using(users, &st.kept, g, flip(s)) {
                        1 => {}
                        0 => {
                            st.pending
                                .insert((!arr.old.contains(&g), g, s == Sense::Forward, p));
                        }
                        _ => {
                            fail(WalkError::Ambiguous { piece: p }, first);
                            return Ok(());
                        }
                    }
                }
            }
            let Some(&arc) = st.pending.iter().next() else {
                found.push(st.kept);
                return Ok(());
            };
            st.pending.remove(&arc);
            let (_, g, forward, p) = arc;
            let s = if forward {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            if kept_using(users, &st.kept, g, flip(s)) == 1 {
                continue;
            }
            let face = arr.pieces[p].0;
            // Undecided pieces of other faces: the other way as they are,
            // then the same way kept reversed.
            let mut choices: Vec<(usize, bool)> = Vec::new();
            // The face's own piece across the edge first: a working surface
            // cutting through a face leaves its pieces either side of a line
            // where, in the result, the face may simply run on.
            let rp = st.kept[p].expect("pending pieces are kept");
            let raw = if rp { s } else { flip(s) };
            for &q in users.get(&(g, raw == Sense::Forward)).into_iter().flatten() {
                if st.kept[q].is_none() && arr.pieces[q].0 == face {
                    choices.push((q, rp));
                }
            }
            for (raw, reversed) in [(flip(s), false), (s, true)] {
                if reversed && !reverse {
                    continue;
                }
                for &q in users.get(&(g, raw == Sense::Forward)).into_iter().flatten() {
                    if st.kept[q].is_none() && arr.pieces[q].0 != face {
                        choices.push((q, reversed));
                    }
                }
            }
            if choices.is_empty() {
                fail(WalkError::Open { piece: p }, first);
                return Ok(());
            }
            for (q, reversed) in choices {
                *tries += 1;
                if *tries > CHOICES {
                    found.push(Vec::new());
                    found.push(Vec::new());
                    return Ok(());
                }
                m.charge(1).map_err(|_| WalkError::Halted { piece: q })?;
                let mut next = st.clone();
                next.kept[q] = Some(reversed);
                next.queue.push(q);
                search_by_calls(arr, users, next, m, tries, found, first, reverse)?;
                if found.len() > 1 {
                    return Ok(());
                }
            }
            return Ok(());
        }
    }

    /// Both searches of one arrangement from `seeds`, tried with and
    /// without reversed pieces under `budget` units: what each found, its
    /// first failure, its tries and its units.
    fn both(arr: &Arrangement, seeds: &[usize], budget: u64, tried: usize) -> bool {
        let mut users: BTreeMap<(usize, bool), Vec<usize>> = BTreeMap::new();
        for (i, (_, arcs)) in arr.pieces.iter().enumerate() {
            for &(g, s) in arcs {
                users.entry((g, s == F)).or_default().push(i);
            }
        }
        let mut state = State {
            kept: vec![None; arr.pieces.len()],
            queue: seeds.to_vec(),
            pending: BTreeSet::new(),
        };
        for &s in seeds {
            state.kept[s] = Some(false);
        }
        let mut branched = false;
        for reverse in [false, true] {
            let run = |calls: bool| {
                let w = crate::work::Work::unlimited().with_budget(budget);
                let m = Meter::new(&w);
                let (mut tries, mut found, mut first) = (tried, Vec::new(), None);
                let f = if calls { search_by_calls } else { search };
                let r = f(
                    arr,
                    &users,
                    state.clone(),
                    &m,
                    &mut tries,
                    &mut found,
                    &mut first,
                    reverse,
                );
                (r, tries, found, first, m.spent())
            };
            let (calls, looped) = (run(true), run(false));
            assert_eq!(looped, calls, "{arr:?} from {seeds:?}, {reverse}");
            branched |= calls.1 > tried + 1;
        }
        branched
    }

    /// The loop visits what the calls did, in their order, on seeded
    /// arrangements: shuffled grids with pieces that fit at some edges and
    /// pieces left out, whole, out of units and out of tries.
    #[test]
    fn the_loop_is_the_calls_step_for_step() {
        let mut x = 0x2733u64;
        let mut next = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        let mut branched = 0;
        for _ in 0..4000 {
            // Closed rings of pieces, each edge used once each way, then
            // strangers on some of their edges.
            let n = 3 + next(8);
            let mut pieces: Vec<(usize, Vec<(usize, Sense)>)> = (0..n)
                .map(|i| (i / (1 + next(2)), vec![(i, F), ((i + 1) % n, R)]))
                .collect();
            for _ in 0..next(6) {
                let sense = |k| if k == 0 { F } else { R };
                let arcs = (0..1 + next(3)).map(|_| (next(n + 2), sense(next(2))));
                let arcs: BTreeMap<usize, Sense> = arcs.collect();
                let at = next(pieces.len() + 1);
                pieces.insert(at, (next(n + 3), arcs.into_iter().collect()));
            }
            let mut a = arrangement(pieces);
            a.old = (0..next(4)).map(|_| next(n)).collect();
            if next(4) == 0 {
                a.laminar.insert(next(n + 2));
            }
            if next(8) == 0 {
                a.clipped.insert(next(n + 2));
            }
            let seeds = [next(a.pieces.len())];
            branched += usize::from(both(&a, &seeds, u64::MAX, 0));
            both(&a, &seeds, next(12) as u64, 0);
            both(&a, &seeds, u64::MAX, CHOICES - next(6));
        }
        assert!(branched > 1000, "{branched} with more than one try");
    }

    /// #2733: a part of thousands of pieces is searched thousands of
    /// choices deep, on a stack of 128 KiB: the calls took 1.9 MB.
    #[test]
    fn a_deep_search_takes_no_stack() {
        for others in [false, true] {
            // A chain, each piece bringing in the next; with `others`, each
            // edge has a second piece to try that closes nothing.
            let n = CHOICES - 1;
            let mut pieces = vec![(0, vec![(0, F)])];
            pieces.extend((1..=n).map(|k| (k, vec![(k - 1, R), (k, F)])));
            pieces.push((n + 1, vec![(n, R)]));
            if others {
                pieces.extend((0..n).map(|k| (n + 2 + k, vec![(k, R), (n + 1 + k, F)])));
            }
            let a = arrangement(pieces);
            let small = std::thread::Builder::new().stack_size(128 << 10);
            let got = small.spawn(move || walk(&a, &[0], &free())).unwrap();
            let got = got.join().unwrap();
            if others {
                // The first closure is whole; trying the others then
                // passes `CHOICES`.
                assert!(matches!(got, Err(WalkError::Ambiguous { .. })), "{got:?}");
            } else {
                assert_eq!(got.unwrap(), vec![Some(false); n + 2]);
            }
        }
    }

    #[test]
    fn a_face_runs_on_across_a_cut() {
        // O and O2 are one face's pieces either side of edge 0, a line
        // another surface cut through it; X (face 2) also takes edge 0
        // back but closes nothing. The face running on closes through Y.
        let a = arrangement(vec![
            (0, vec![(0, F)]),
            (0, vec![(0, R), (1, F)]),
            (1, vec![(1, R)]),
            (2, vec![(0, R), (3, F)]),
        ]);
        assert_eq!(
            walk(&a, &[0], &free()).unwrap(),
            vec![Some(false), Some(false), Some(false), None]
        );
    }

    #[test]
    fn a_closure_without_reversed_pieces_is_preferred() {
        // U closes edge 0 as it is, V kept reversed would too: only where
        // nothing closes as it is does the search reverse a piece.
        let a = arrangement(vec![
            (0, vec![(0, F)]),
            (1, vec![(0, R)]),
            (2, vec![(0, F)]),
        ]);
        assert_eq!(
            walk(&a, &[0], &free()).unwrap(),
            vec![Some(false), Some(false), None]
        );
    }

    #[test]
    fn an_ambiguous_walk_names_where_its_closures_differ() {
        // The cube with a second top (piece 6) using the top's edges the
        // same way: two closures, which differ first at piece 1.
        let mut arr = cube();
        let top = arr.pieces[1].1.clone();
        arr.pieces.push((1, top));
        assert_eq!(
            walk(&arr, &[0], &free()),
            Err(WalkError::Ambiguous { piece: 1 })
        );
    }
}
