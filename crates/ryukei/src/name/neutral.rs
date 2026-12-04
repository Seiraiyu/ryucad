//! Neutral keys (design 1170, plan 25.C): a heal and a re-trim run under
//! a key of the kernel's own, on names that depend on nothing but the
//! body, so every tie they break by name is broken alike under any
//! caller's key; their results are then named as the caller's key names
//! them. Names a run keeps go back to what they were; names it makes are
//! derived again under the caller's key from their recorded parents
//! ([`super::record::Derivations::rekey`]), a stretch the deriving site
//! sorted by value sorted again there.
#![allow(dead_code)] // wired in by Tasks 8 and 9 (plan 25.C)

use super::record::{Derivations, recording};
use super::{Journal, Name, OpKey};
use crate::topo::{Body, EntityId};
use crate::{Error, TopologyError};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// The key every heal runs under.
pub(crate) fn heal_key() -> OpKey {
    OpKey::from_bytes(b"ryukei.heal.neutral.1")
}

/// The key every re-trim runs under.
pub(crate) fn retrim_key() -> OpKey {
    OpKey::from_bytes(b"ryukei.retrim.neutral.1")
}

/// Each name `body` holds to a neutral one made from its entity's kind
/// and slot: distinct, and depending on nothing but the body's arrays.
pub(crate) fn index_names(body: &Body) -> BTreeMap<Name, Name> {
    let at =
        |kind: u128, i: usize| Name::from_u128((0x6e65_7574_u128 << 96) | (kind << 64) | i as u128);
    body.names
        .iter()
        .map(|(&n, &e)| {
            let m = match e {
                EntityId::Face(x) => at(1, x.index()),
                EntityId::Edge(x) => at(2, x.index()),
                EntityId::Vertex(x) => at(3, x.index()),
                EntityId::Region(x) => at(4, x.index()),
                EntityId::Shell(x) => at(5, x.index()),
                EntityId::Loop(x) => at(6, x.index()),
                EntityId::Fin(x) => at(7, x.index()),
            };
            (n, m)
        })
        .collect()
}

/// How a neutral run's names go back to the caller's: a name in `to`'s
/// values is the input name it stood for; a recorded one is derived again
/// under `key`; any other (a recipe's, an ordinal) is as it is.
pub(crate) struct Back<'a> {
    seen: &'a Derivations,
    neutral: OpKey,
    key: OpKey,
    memo: RefCell<BTreeMap<Name, Name>>,
}

impl<'a> Back<'a> {
    pub(crate) fn new(
        seen: &'a Derivations,
        neutral: OpKey,
        key: OpKey,
        to: &BTreeMap<Name, Name>,
    ) -> Self {
        Back {
            seen,
            neutral,
            key,
            memo: RefCell::new(to.iter().map(|(old, new)| (*new, *old)).collect()),
        }
    }

    pub(crate) fn name(&self, n: Name) -> Name {
        self.seen
            .rekey(self.neutral, self.key, n, &mut self.memo.borrow_mut())
    }
}

/// `op`, run on `body` renamed by `to` (its input in neutral names; empty
/// for a heal, whose input has none), recorded; its body and journal
/// named as `key` names them. A name the body holds that is neither an
/// input's nor recorded is a kernel fault (`Error::Topology`), never a
/// silent fallback. A refusal's names are renamed back too.
pub(crate) fn wrapped<T>(
    key: OpKey,
    neutral: OpKey,
    to: &BTreeMap<Name, Name>,
    op: impl FnOnce() -> Result<(Body, Journal, T), Error>,
    rename: impl FnOnce(T, &dyn Fn(Name) -> Name) -> T,
) -> Result<(Body, Journal, T), Error> {
    let (out, seen) = recording(op);
    let back = Back::new(&seen, neutral, key, to);
    let f = |n: Name| back.name(n);
    let (body, journal, extra) = out.map_err(|e| e.renamed(&f))?;
    let kept: BTreeSet<Name> = to.values().copied().collect();
    if body
        .names
        .keys()
        .any(|n| !kept.contains(n) && !seen.has(*n))
    {
        return Err(Error::Topology(TopologyError::Inconsistent));
    }
    let body = body
        .renamed(f)
        .ok_or(Error::Topology(TopologyError::Inconsistent))?;
    let journal = journal.renamed(f);
    let extra = rename(extra, &f);
    Ok((body, journal, extra))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rigid;
    use crate::name::Role;
    use crate::primitive;

    fn block(k: u128) -> Body {
        primitive::block(OpKey(k), 1.0, 0.6, 0.4, &Rigid::IDENTITY)
            .unwrap()
            .0
    }

    /// Index names are distinct, one a named entity, and depend on the
    /// body's arrays alone: two keys' blocks get the same ones.
    #[test]
    fn index_names_are_distinct_and_by_slot() {
        let (a, b) = (block(1), block(2));
        let (ta, tb) = (index_names(&a), index_names(&b));
        assert_eq!(ta.len(), a.names.len());
        let values: BTreeSet<Name> = ta.values().copied().collect();
        assert_eq!(values.len(), ta.len());
        let by_entity = |b: &Body, t: &BTreeMap<Name, Name>| -> BTreeMap<EntityId, Name> {
            b.names.iter().map(|(n, e)| (*e, t[n])).collect()
        };
        assert_eq!(by_entity(&a, &ta), by_entity(&b, &tb));
    }

    /// A kept name comes back as it was; a made name comes back derived
    /// under the caller's key from its recorded parents; a name neither
    /// kept nor recorded is a fault; a refusal's names come back too.
    #[test]
    fn the_wrap_names_its_result_as_the_callers_key() {
        let body = block(1);
        let to = index_names(&body);
        let nb = body.renamed(|n| to[&n]).unwrap();
        let (key, neutral) = (OpKey(5), retrim_key());
        let f0 = body.faces().next().unwrap();
        let kept = body.faces[f0].name;
        // Kept: the body back as it was.
        let (b, _, ()) = wrapped(
            key,
            neutral,
            &to,
            || Ok((nb.clone(), Journal::new(), ())),
            |(), _| (),
        )
        .unwrap();
        assert_eq!(b.dump(), body.dump());
        // Made: one face renamed to a name derived under the neutral key
        // from a kept one.
        let made = |k: OpKey, parent: Name| Name::derive(k, Role::NewFace, &[parent]);
        let (b, _, ()) = wrapped(
            key,
            neutral,
            &to,
            || {
                let mut out = nb.clone();
                let n = made(neutral, to[&kept]);
                out.rename(EntityId::Face(f0), n);
                Ok((out, Journal::new(), ()))
            },
            |(), _| (),
        )
        .unwrap();
        assert_eq!(b.faces[f0].name, made(key, kept));
        // Unrecorded: a fault.
        let r = wrapped(
            key,
            neutral,
            &to,
            || {
                let mut out = nb.clone();
                out.rename(EntityId::Face(f0), Name::from_u128(77));
                Ok((out, Journal::new(), ()))
            },
            |(), _| (),
        );
        assert_eq!(r.err(), Some(Error::Topology(TopologyError::Inconsistent)));
        // A refusal at an input face names the caller's face.
        let r: Result<(Body, Journal, ()), Error> = wrapped(
            key,
            neutral,
            &to,
            || Err(crate::TweakError::HealAmbiguous { face: to[&kept] }.into()),
            |(), _| (),
        );
        assert_eq!(
            r.err(),
            Some(crate::TweakError::HealAmbiguous { face: kept }.into())
        );
    }
}
