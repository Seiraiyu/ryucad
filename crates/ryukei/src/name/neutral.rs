//! Neutral keys (design 1170, plan 25.C): a heal and a re-trim run under
//! a key of the kernel's own, on names that depend on nothing but the
//! body, so every tie they break by name is broken alike under any
//! caller's key; their results are then named as the caller's key names
//! them. Names a run keeps go back to what they were; names it makes are
//! derived again under the caller's key from their recorded parents
//! ([`super::record::Derivations::rekey`]), a stretch the deriving site
//! sorted by value sorted again there.

use super::record::{Derivations, recording};
use super::{Journal, Name, OpKey};
use crate::topo::{Body, EntityId};
use crate::{Error, TopologyError};
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The key every heal runs under.
pub(crate) fn heal_key() -> OpKey {
    OpKey::from_bytes(b"ryukei.heal.neutral.1")
}

/// The key every re-trim runs under.
pub(crate) fn retrim_key() -> OpKey {
    OpKey::from_bytes(b"ryukei.retrim.neutral.1")
}

/// The key every boolean runs under (ryukei 31.C, #1711).
pub(crate) fn boolean_key() -> OpKey {
    OpKey::from_bytes(b"ryukei.boolean.neutral.1")
}

/// The key every blend runs under (ryukei 31.C, #1711).
pub(crate) fn blend_key() -> OpKey {
    OpKey::from_bytes(b"ryukei.blend.neutral.1")
}

/// Each name `body` holds to a neutral one made from its entity's kind
/// and slot: distinct, and depending on nothing but the body's arrays.
pub(crate) fn index_names(body: &Body) -> BTreeMap<Name, Name> {
    index_names_of(body, 0)
}

/// [`index_names`] for operand `op` of several (a boolean's target and
/// tools): distinct across the operands too. Operand 0's are
/// [`index_names`]' own.
pub(crate) fn index_names_of(body: &Body, op: u32) -> BTreeMap<Name, Name> {
    let at = |kind: u128, i: usize| {
        Name::from_u128((0x6e65_7574_u128 << 96) | ((op as u128) << 72) | (kind << 64) | i as u128)
    };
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
    /// The way back: `from` maps each neutral name to the caller's name it
    /// stood for.
    pub(crate) fn from(
        seen: &'a Derivations,
        neutral: OpKey,
        key: OpKey,
        from: &BTreeMap<Name, Name>,
    ) -> Self {
        Back {
            seen,
            neutral,
            key,
            memo: RefCell::new(from.clone()),
        }
    }

    /// A key of the run as the caller's run would have made it.
    pub(crate) fn key(&self, k: OpKey) -> OpKey {
        self.seen
            .rekey_key(self.neutral, self.key, k, &mut self.memo.borrow_mut())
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
    let from: BTreeMap<Name, Name> = to.iter().map(|(old, new)| (*new, *old)).collect();
    wrapped_from(key, neutral, &from, op, rename)
}

/// [`wrapped`], given the way back: each neutral name to the input name
/// it stood for (several operands may share an input name, each under a
/// neutral name of its own).
pub(crate) fn wrapped_from<T>(
    key: OpKey,
    neutral: OpKey,
    from: &BTreeMap<Name, Name>,
    op: impl FnOnce() -> Result<(Body, Journal, T), Error>,
    rename: impl FnOnce(T, &dyn Fn(Name) -> Name) -> T,
) -> Result<(Body, Journal, T), Error> {
    wrap(key, neutral, from, None, op, rename)
}

/// [`wrapped_from`], the result's recipes written again as `key`'s run
/// would have written them (ryukei 31.C): a recipe the run derived names
/// its key and parents as the caller's, a parent's recipe inlined by the
/// same rule, taken from the run or from `inputs` (the operands in
/// neutral names). Blends and booleans ask for it; heals and re-trims
/// don't yet (#1824).
pub(crate) fn wrapped_with_recipes<T>(
    key: OpKey,
    neutral: OpKey,
    from: &BTreeMap<Name, Name>,
    inputs: &[&Body],
    op: impl FnOnce() -> Result<(Body, Journal, T), Error>,
    rename: impl FnOnce(T, &dyn Fn(Name) -> Name) -> T,
) -> Result<(Body, Journal, T), Error> {
    wrap(key, neutral, from, Some(inputs), op, rename)
}

fn wrap<T>(
    key: OpKey,
    neutral: OpKey,
    from: &BTreeMap<Name, Name>,
    inputs: Option<&[&Body]>,
    op: impl FnOnce() -> Result<(Body, Journal, T), Error>,
    rename: impl FnOnce(T, &dyn Fn(Name) -> Name) -> T,
) -> Result<(Body, Journal, T), Error> {
    let (out, seen) = recording(op);
    let back = Back::from(&seen, neutral, key, from);
    let f = |n: Name| back.name(n);
    let (mut body, journal, extra) = out.map_err(|e| e.renamed(&f))?;
    if body
        .names
        .keys()
        .any(|n| !from.contains_key(n) && !seen.has(*n))
    {
        return Err(Error::Topology(TopologyError::Inconsistent));
    }
    if let Some(inputs) = inputs {
        recipes_back(&mut body, &seen, &back, inputs);
    }
    let body = body
        .renamed(f)
        .ok_or(Error::Topology(TopologyError::Inconsistent))?;
    let journal = journal.renamed(f);
    let extra = rename(extra, &f);
    Ok((body, journal, extra))
}

/// `body`'s recipes (still keyed by neutral names) written again as the
/// caller's run would have written them: each recipe the run derived from
/// its recorded kind, role, key and parents mapped back, its sorted
/// stretch sorted again by the caller's names, each parent's recipe
/// inlined while at most [`crate::euler::RECIPE_INLINE`] bytes, else the
/// parent's name. Any other recipe (an input's) is as it is.
fn recipes_back(body: &mut Body, seen: &Derivations, back: &Back, inputs: &[&Body]) {
    let Some(recipes) = body.recipes.take() else {
        return;
    };
    let mut memo: BTreeMap<Name, Option<String>> = BTreeMap::new();
    let out = recipes
        .into_iter()
        .map(|(n, r)| {
            let again = caller_recipe(n, seen, back, inputs, &mut memo);
            (n, again.unwrap_or(r))
        })
        .collect();
    body.recipes = Some(out);
}

/// The recipe `key`'s run gives neutral name `n`, when the run derived it
/// with a recipe.
fn caller_recipe(
    n: Name,
    seen: &Derivations,
    back: &Back,
    inputs: &[&Body],
    memo: &mut BTreeMap<Name, Option<String>>,
) -> Option<String> {
    if let Some(r) = memo.get(&n) {
        return r.clone();
    }
    let out = match (seen.names.get(&n), seen.recipes.get(&n)) {
        (Some(d), Some(w)) => {
            let key = back.key(d.key);
            let mut parents: Vec<(Name, Name, bool)> = d
                .parents
                .iter()
                .zip(&w.held)
                .map(|(&p, &held)| (back.name(p), p, held))
                .collect();
            if let Some(r) = &d.sorted {
                parents[r.clone()].sort_by_key(|x| x.0);
            }
            let parts: Vec<String> = parents
                .iter()
                .map(|&(c, p, held)| {
                    let r = held
                        .then(|| {
                            caller_recipe(p, seen, back, inputs, memo).or_else(|| {
                                inputs.iter().find_map(|b| b.recipe(p)).map(String::from)
                            })
                        })
                        .flatten();
                    match r {
                        Some(r) if r.len() <= crate::euler::RECIPE_INLINE => r,
                        _ => c.to_string(),
                    }
                })
                .collect();
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            Some(super::recipe(&w.kind, key, d.role, &parts))
        }
        _ => None,
    };
    memo.insert(n, out.clone());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rigid;
    use crate::name::Derive;
    use crate::name::Role;
    use crate::primitive;
    use std::collections::BTreeSet;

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

    /// Two operands holding the same names get distinct neutral ones, and
    /// a run over both comes back in the caller's names (ryukei 31.C).
    #[test]
    fn several_operands_have_distinct_neutral_names() {
        let (a, b) = (block(1), block(1));
        let (ta, tb) = (index_names_of(&a, 0), index_names_of(&b, 1));
        let both: BTreeSet<Name> = ta.values().chain(tb.values()).copied().collect();
        assert_eq!(both.len(), ta.len() + tb.len());
        assert_eq!(index_names_of(&a, 0), index_names(&a));
        let mut from: BTreeMap<Name, Name> = BTreeMap::new();
        from.extend(ta.iter().map(|(o, n)| (*n, *o)));
        from.extend(tb.iter().map(|(o, n)| (*n, *o)));
        let nb = b.renamed(|n| tb[&n]).unwrap();
        let (out, _, ()) = wrapped_from(
            OpKey(5),
            boolean_key(),
            &from,
            || Ok((nb.clone(), Journal::new(), ())),
            |(), _| (),
        )
        .unwrap();
        assert_eq!(out.dump(), b.dump());
        assert_ne!(blend_key(), boolean_key());
    }
}
