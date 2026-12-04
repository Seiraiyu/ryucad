//! Deleting faces (design 399, plan 13.B): each connected set of deleted
//! faces is healed by a cap, where every edge round it lies on a hole of
//! one surviving face (that face loses the hole, nothing is constructed),
//! or by growth, where the neighbours round the gap are extended until
//! they meet (the local re-trim with the faces taken away).

pub(crate) mod cap;
pub(crate) mod feature;
pub(crate) mod grow;
pub(crate) mod hole;
pub(crate) mod sets;

#[cfg(test)]
mod tests;

pub use feature::feature_faces;

use crate::name::{Event, Journal, Name, OpKey};
use crate::topo::{Body, BodyKind, FaceId};
use crate::work::{Meter, Work};
use crate::{Error, TweakError};
use std::collections::BTreeSet;

/// How a deleted set's gap is closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Heal {
    /// A cap where one closes the set, else growth.
    #[default]
    Auto,
    /// Only a cap: each edge round the set on a hole of one face.
    Cap,
    /// Only growth: the neighbours extended until they meet.
    Grow,
}

/// The faces to delete and how their gaps heal.
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteSpec {
    pub faces: Vec<Name>,
    pub heal: Heal,
}

/// The least name among `faces`.
pub(crate) fn least(body: &Body, faces: &BTreeSet<FaceId>) -> Name {
    faces
        .iter()
        .map(|&f| body.faces[f].name)
        .min()
        .expect("a set holds a face")
}

/// `body` with `spec.faces` taken away and each gap they leave closed:
/// a new body and the journal. Refusals are `Error::InvalidTweak`, made
/// before anything is built.
pub fn delete_faces(key: OpKey, body: &Body, spec: &DeleteSpec) -> Result<(Body, Journal), Error> {
    delete_faces_with(key, body, spec, &Work::unlimited())
}

/// [`delete_faces`] under `work`.
pub fn delete_faces_with(
    key: OpKey,
    body: &Body,
    spec: &DeleteSpec,
    work: &Work,
) -> Result<(Body, Journal), Error> {
    crate::work::run(work, |meter| delete_faces_in(key, body, spec, meter))
}

pub(crate) fn delete_faces_in(
    key: OpKey,
    body: &Body,
    spec: &DeleteSpec,
    m: &Meter,
) -> Result<(Body, Journal), Error> {
    let deleted: BTreeSet<FaceId> = super::resolve(body, spec.faces.iter().copied())?
        .into_iter()
        .collect();
    let all = sets::sets(body, &deleted);
    // A set nothing surrounds (every face of a shell) leaves no gap to heal.
    if let Some(s) = all.iter().find(|s| s.boundary.is_empty()) {
        return Err(TweakError::GapNotHealed {
            face: least(body, &s.faces),
        }
        .into());
    }
    m.charge(all.len() as u64).map_err(|_| {
        Error::from(TweakError::Uncertain {
            at: least(body, &deleted),
        })
    })?;
    let (caps, grows): (Vec<&sets::Set>, Vec<&sets::Set>) =
        all.iter().partition(|s| s.closable(body));
    match spec.heal {
        Heal::Cap if !grows.is_empty() => {
            return Err(TweakError::CapNotOnFace {
                face: least(body, &grows[0].faces),
            }
            .into());
        }
        Heal::Grow if !caps.is_empty() => {
            return Err(TweakError::GrowWouldCap {
                face: least(body, &caps[0].faces),
            }
            .into());
        }
        _ => {}
    }
    // A cap keeps the body's kind, so growth on a sheet is refused before
    // anything is built.
    if !grows.is_empty() && body.kind() != BodyKind::Solid {
        return Err(Error::NotASolid {
            op: "delete faces by growth",
        });
    }
    let (mut out, mut journal) = (body.clone(), Journal::new());
    if !caps.is_empty() {
        (out, journal) = cap::cap(key, body, &caps, m)?;
    }
    // Each set grows on its own, in order, on what the
    // sets before it left: separate gaps' choices would otherwise multiply
    // in one walk (NIST CTC 01's three fillets, each grown alone in
    // 0.7 s, together passed its 4,096 choices).
    // In order of each set's least face slot (plan 25.C): its least name
    // would follow the caller's key.
    let mut by_slot: Vec<(usize, BTreeSet<Name>)> = grows
        .iter()
        .map(|s| {
            let least = s.faces.iter().map(|f| f.index()).min().unwrap_or(0);
            (least, s.faces.iter().map(|&f| body.faces[f].name).collect())
        })
        .collect();
    by_slot.sort_by_key(|x| x.0);
    let order: Vec<BTreeSet<Name>> = by_slot.into_iter().map(|x| x.1).collect();
    // A set refused after others grew is grown first, and the delete
    // started again, once (plan 25.C): which set grows first is the
    // body's slot order, not the work the ladder needs.
    (out, journal) = match grow_in_order(key, &out, &journal, &order, m) {
        Ok(x) => x,
        Err((at, Error::InvalidTweak(_))) if at > 0 => {
            let mut again = order.clone();
            let first = again.remove(at);
            again.insert(0, first);
            grow_in_order(key, &out, &journal, &again, m).map_err(|(_, e)| e)?
        }
        Err((_, e)) => return Err(e),
    };
    // A name Modified by the cap that the growth took away is gone.
    let kept: Vec<Event> = journal
        .events()
        .iter()
        .filter(|e| !matches!(e, Event::Modified(n) if out.by_name(*n).is_none()))
        .cloned()
        .collect();
    let mut j = Journal::new();
    for e in kept {
        j.push(e);
    }
    Ok((out, j))
}

/// Each set of `order` grown on its own, in order, on what the sets before
/// it left, from `out` and `journal` (the caps' result): the body and
/// journal, or the index of the set that refused and why.
fn grow_in_order(
    key: OpKey,
    out: &Body,
    journal: &Journal,
    order: &[BTreeSet<Name>],
    m: &Meter,
) -> Result<(Body, Journal), (usize, Error)> {
    let (mut out, mut journal) = (out.clone(), journal.clone());
    for (at, names) in order.iter().enumerate() {
        let ids: BTreeSet<FaceId> = out
            .faces()
            .filter(|&f| names.contains(&out.faces[f].name))
            .collect();
        // A growth before it took this set's faces away (a small rounded
        // corner's ball re-trimmed with its other fillet, #979): what was
        // asked can't be done as asked, so it is refused, never re-trimmed
        // over nothing.
        if ids.is_empty() {
            return Err((
                at,
                TweakError::GapNotHealed {
                    face: *names.iter().next().expect("a set holds a face"),
                }
                .into(),
            ));
        }
        let (grown, j) = grow::grow(key, &out, &ids, m).map_err(|e| (at, e))?;
        out = grown;
        for e in j.events() {
            if !journal.events().contains(e) {
                journal.push(e.clone());
            }
        }
    }
    Ok((out, journal))
}
