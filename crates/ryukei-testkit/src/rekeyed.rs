//! Key sweeps (design 1170): a kernel operation run under several keys,
//! each result renamed to the first key's names, to say whether the key
//! chose anything. An operation is key-independent when every key gives
//! the first key's result bit for bit after renaming.
//!
//! A case is a function of one key. Keys it makes from that key must be
//! made with [`OpKey::from_bytes`] over bytes holding the key's sixteen
//! little-endian bytes, so the renaming follows them
//! ([`ryukei::name::record::Derivations::rekey_key`]).
//!
//! The renaming is [`Derivations::rekey`]'s, with one difference: a name
//! derived from parents in ascending order may have had them sorted by
//! value (an edge's faces as a `BTreeSet<Name>`, or a face's cutters after
//! the face), and their order under another key is that key's. Such a
//! name is derived again from its parents as recorded and, where the
//! first key's run made no such name, with each ascending stretch of them
//! sorted, and is whichever the first key's run made ([`Renaming`]).
//! Journals compare as sets of events, and errors with each list of names
//! as a set: an operation reports events, and a refusal its faces, in its
//! names' order.

use ryukei::Error;
use ryukei::name::Derive;
use ryukei::name::record::Derived;
use ryukei::name::record::{Derivations, recording};
use ryukei::name::{Event, Journal, Name, OpKey};
use ryukei::topo::Body;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// What a case makes.
pub type Made = Result<(Body, Journal), Error>;

/// One key's result against the first key's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The same body, journal or refusal after renaming.
    Same,
    /// Both built, and the bodies or journals differ. `names_alike`:
    /// the same set of names. `unnamed_alike`: the same topology and
    /// geometry in the same order, names apart.
    Body {
        names_alike: bool,
        unnamed_alike: bool,
    },
    /// One built and one refused, or they refused differently.
    Outcome,
    /// One of the two was cancelled; nothing is said.
    Stopped,
}

/// `n` keys for a sweep, the same on every run.
pub fn keys(n: usize) -> Vec<OpKey> {
    (0..n)
        .map(|i| OpKey::from_bytes(format!("ryukei.rekeyed.{i}").as_bytes()))
        .collect()
}

/// `case` under `key` on a pool of one thread, with every name and key
/// it derived. One thread, because a recording is its thread's alone;
/// a scoped thread, so a caller already inside a pool doesn't run its
/// own pool's tasks while it waits.
pub fn recorded(key: OpKey, case: &(impl Fn(OpKey) -> Made + Sync)) -> (Made, Derivations) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .expect("a pool of one thread");
    std::thread::scope(|s| {
        s.spawn(|| pool.install(|| recording(|| case(key))))
            .join()
            .expect("the case panicked")
    })
}

fn names(b: &Body) -> BTreeSet<Name> {
    b.faces()
        .map(|f| b.face(f).unwrap().name)
        .chain(b.edges().map(|e| b.edge(e).unwrap().name))
        .chain(b.vertices().map(|v| b.vertex(v).unwrap().name))
        .collect()
}

/// Whether two journals hold the same events, in any order, a split's
/// children in any order: an operation reports events, and a split its
/// children, in its names' order, which is another under another key's
/// names (`Journal::renamed` sorts a merge's parents and a replacement's
/// names again, but not a split's children).
fn same_events(a: &Journal, b: &Journal) -> bool {
    let sorted = |j: &Journal| {
        let mut v: Vec<String> = j
            .events()
            .iter()
            .map(|e| match e {
                Event::Split { parent, children } => {
                    let mut c = children.clone();
                    c.sort();
                    format!(
                        "{:?}",
                        Event::Split {
                            parent: *parent,
                            children: c
                        }
                    )
                }
                e => format!("{e:?}"),
            })
            .collect();
        v.sort();
        v
    };
    sorted(a) == sorted(b)
}

/// An error's `Debug` text with every `Name(<32 hex digits>)` renamed.
fn error_text(e: &Error, map: &impl Fn(Name) -> Name) -> String {
    let text = format!("{e:?}");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find("Name(") {
        let (head, tail) = rest.split_at(at + 5);
        out.push_str(head);
        let hex = tail
            .get(..32)
            .and_then(|h| u128::from_str_radix(h, 16).ok());
        match hex {
            Some(x) if tail[32..].starts_with(')') => {
                out.push_str(&format!("{:032x}", map(Name::from_u128(x)).to_u128()));
                rest = &tail[32..];
            }
            _ => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// `text` with each bracketed list of names sorted: an error naming a
/// pair of faces names them in its names' order, which is another under
/// another key's names.
fn lists_sorted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let (head, tail) = rest.split_at(open + 1);
        out.push_str(head);
        let Some(close) = tail.find(']') else {
            rest = tail;
            continue;
        };
        let inner = &tail[..close];
        let mut items: Vec<&str> = inner.split(", ").collect();
        if !inner.contains('[') && items.iter().all(|x| x.starts_with("Name(")) {
            items.sort();
            out.push_str(&items.join(", "));
        } else {
            out.push_str(inner);
        }
        rest = &tail[close..];
    }
    out.push_str(rest);
    out
}

/// Every stretch `i..j` (two or more) of `parents` that ascends: where a
/// set sorted by value may sit (a face's cutters after the face itself).
fn sorted_runs(parents: &[Name]) -> impl Iterator<Item = (usize, usize)> {
    let n = parents.len();
    let mut runs = Vec::new();
    for i in 0..n {
        for j in (i + 2..=n).rev() {
            if parents[i..j].windows(2).all(|w| w[0] < w[1]) {
                runs.push((i, j));
            }
        }
    }
    runs.into_iter()
}

/// Names made under one key renamed to another's: [`Derivations::rekey`],
/// but where a name's recorded parents ascend, derived from them as
/// recorded or sorted, whichever the target run made (`made`).
pub struct Renaming<'a> {
    d: &'a Derivations,
    from: OpKey,
    to: OpKey,
    made: &'a Derivations,
    memo: RefCell<BTreeMap<Name, Name>>,
}

impl<'a> Renaming<'a> {
    /// Names `d` recorded under `from` to `to`'s, against `made`, what the
    /// run under `to` recorded.
    pub fn new(d: &'a Derivations, from: OpKey, to: OpKey, made: &'a Derivations) -> Self {
        Renaming {
            d,
            from,
            to,
            made,
            memo: RefCell::new(BTreeMap::new()),
        }
    }

    /// `n` renamed.
    pub fn name(&self, n: Name) -> Name {
        if let Some(m) = self.memo.borrow().get(&n) {
            return *m;
        }
        let out = match self.d.names.get(&n) {
            Some(Derived {
                key,
                role,
                parents,
                sorted,
            }) => {
                let key = self.key(*key);
                let mut mapped: Vec<Name> = parents.iter().map(|p| self.name(*p)).collect();
                if let Some(r) = sorted {
                    mapped[r.clone()].sort();
                }
                let plain = Name::derive(key, *role, &mapped);
                if self.made.has(plain) {
                    plain
                } else {
                    sorted_runs(parents)
                        .map(|(i, j)| {
                            let mut v = mapped.clone();
                            v[i..j].sort();
                            Name::derive(key, *role, &v)
                        })
                        .find(|c| self.made.has(*c))
                        .unwrap_or(plain)
                }
            }
            None => n,
        };
        self.memo.borrow_mut().insert(n, out);
        out
    }

    /// A key renamed, as [`Derivations::rekey_key`] does.
    pub fn key(&self, k: OpKey) -> OpKey {
        if k == self.from {
            return self.to;
        }
        let as_name = Name::from_u128(k.0);
        if self.d.names.contains_key(&as_name) {
            return OpKey(self.name(as_name).to_u128());
        }
        if let Some(bytes) = self.d.keys.get(&k) {
            let (f, t) = (self.from.0.to_le_bytes(), self.to.0.to_le_bytes());
            let mut b = bytes.clone();
            let mut i = 0;
            let mut hit = false;
            while i + 16 <= b.len() {
                if b[i..i + 16] == f {
                    b[i..i + 16].copy_from_slice(&t);
                    hit = true;
                    i += 16;
                } else {
                    i += 1;
                }
            }
            if hit {
                return OpKey::from_bytes(&b);
            }
        }
        k
    }
}

/// `got`, made under `key` with derivations `d`, against `base`, made
/// under `first` with derivations `d0`.
pub fn compare(
    first: OpKey,
    base: &Made,
    d0: &Derivations,
    key: OpKey,
    got: &Made,
    d: &Derivations,
) -> Verdict {
    if matches!(base, Err(Error::Cancelled)) || matches!(got, Err(Error::Cancelled)) {
        return Verdict::Stopped;
    }
    let r = Renaming::new(d, key, first, d0);
    let map = |n: Name| r.name(n);
    match (got, base) {
        (Ok((b, j)), Ok((b0, j0))) => {
            let unnamed_alike = b.dump_unnamed() == b0.dump_unnamed();
            let Some(r) = b.renamed(map) else {
                return Verdict::Body {
                    names_alike: false,
                    unnamed_alike,
                };
            };
            if r.dump() == b0.dump() && same_events(&j.renamed(map), j0) {
                Verdict::Same
            } else {
                Verdict::Body {
                    names_alike: names(&r) == names(b0),
                    unnamed_alike,
                }
            }
        }
        (Err(e), Err(e0)) => {
            if lists_sorted(&error_text(e, &map)) == lists_sorted(&format!("{e0:?}")) {
                Verdict::Same
            } else {
                Verdict::Outcome
            }
        }
        _ => Verdict::Outcome,
    }
}

/// `case` under each of `keys`: every key after the first against the
/// first, in order.
pub fn sweep(keys: &[OpKey], case: impl Fn(OpKey) -> Made + Sync) -> Vec<Verdict> {
    let (first, rest) = keys.split_first().expect("a sweep has keys");
    let (base, d0) = recorded(*first, &case);
    rest.iter()
        .map(|k| {
            let (got, d) = recorded(*k, &case);
            compare(*first, &base, &d0, *k, &got, &d)
        })
        .collect()
}

/// Whether every verdict is [`Verdict::Same`] or [`Verdict::Stopped`].
pub fn independent(verdicts: &[Verdict]) -> bool {
    verdicts
        .iter()
        .all(|v| matches!(v, Verdict::Same | Verdict::Stopped))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal's pair of names compares as a set; other lists keep
    /// their order.
    #[test]
    fn lists_of_names_compare_as_sets() {
        let a = "InvalidLoft(Uncertain { faces: [Name(b), Name(a)] })";
        let b = "InvalidLoft(Uncertain { faces: [Name(a), Name(b)] })";
        assert_eq!(lists_sorted(a), lists_sorted(b));
        assert_eq!(lists_sorted("x [2, 1]"), "x [2, 1]");
        assert_eq!(
            lists_sorted("[Name(b)] [Name(a), [1]]"),
            "[Name(b)] [Name(a), [1]]"
        );
    }

    /// A refusal's names are renamed before comparing: the same refusal
    /// at a renamed face compares equal, at another face it doesn't.
    #[test]
    fn a_refusals_names_are_renamed() {
        let (a, b, c) = (
            Name::from_u128(0xa),
            Name::from_u128(0xb),
            Name::from_u128(0xc),
        );
        let map = |n: Name| if n == a { b } else { n };
        let at = |n: Name| -> Error { ryukei::TweakError::HealAmbiguous { face: n }.into() };
        assert_eq!(error_text(&at(a), &map), format!("{:?}", at(b)));
        assert_ne!(error_text(&at(c), &map), format!("{:?}", at(b)));
        // A pair named in another order compares as a set.
        let pair = |x: Name, y: Name| -> Error {
            ryukei::TweakError::SelfIntersecting { faces: [x, y] }.into()
        };
        assert_eq!(
            lists_sorted(&error_text(&pair(c, a), &map)),
            lists_sorted(&format!("{:?}", pair(b, c)))
        );
    }
}
