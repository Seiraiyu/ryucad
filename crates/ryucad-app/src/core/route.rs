//! Where what the window has open sits in the project (#2403): the
//! assemblies down to it, or that several ways lead there. The strip over
//! the model says it, and never guesses one way of several.

use std::collections::{BTreeMap, BTreeSet};

/// Who uses what, from `part.uses`; made again only when it changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Uses {
    /// Whether each part is an assembly.
    parts: BTreeMap<String, bool>,
    /// What places or inserts each part, in name order.
    users: BTreeMap<String, Vec<String>>,
    /// The assemblies nothing uses, in name order.
    tops: Vec<String>,
    /// The tops above each part, as far as it matters.
    over: BTreeMap<String, Over>,
    /// Every assembly's uses were given.
    known: bool,
}

/// The top assemblies above a part: none (no entry), one, or more.
#[derive(Clone, Debug, PartialEq)]
enum Over {
    One(String),
    More,
}

/// What is above what is open.
#[derive(Clone, Debug, PartialEq)]
pub enum Above {
    /// What it is in, the top first; empty for a top.
    Path(Vec<String>),
    /// Several ways lead down to it.
    Several {
        /// The one top they all start at, if they do.
        top: Option<String>,
        /// What uses the first of `below`, or what is open when that is
        /// empty: two or more.
        by: Vec<String>,
        /// The steps known from there down to what is open.
        below: Vec<String>,
    },
    /// Nothing uses it, though the project has assemblies.
    Unused,
    /// Nothing says (an older daemon, or not yet).
    Unknown,
}

impl Uses {
    /// From each part's ID, whether it is an assembly, and what it uses.
    /// Without an assembly's uses (they haven't come, or the daemon is an
    /// older one) nothing is known.
    pub fn new<'a, U>(parts: impl IntoIterator<Item = (&'a str, bool, Option<U>)>) -> Uses
    where
        U: IntoIterator<Item = &'a str>,
    {
        let mut u = Uses {
            known: true,
            ..Uses::default()
        };
        for (id, assembly, uses) in parts {
            u.parts.insert(id.to_owned(), assembly);
            u.known &= uses.is_some() || !assembly;
            for used in uses.into_iter().flatten().filter(|p| *p != id) {
                u.users.entry(used.to_owned()).or_default().push(id.into());
            }
        }
        u.known &= !u.parts.is_empty();
        for by in u.users.values_mut() {
            by.sort();
            by.dedup();
        }
        u.tops = (u.parts.iter())
            .filter(|(id, assembly)| **assembly && !u.users.contains_key(*id))
            .map(|(id, _)| id.clone())
            .collect();
        u.over = u.over();
        u
    }

    /// The tops over every part. Each part's answer changes at most twice
    /// (one, then more), so this is linear in the uses, cycles or not.
    fn over(&self) -> BTreeMap<String, Over> {
        let mut used: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (part, by) in &self.users {
            for b in by {
                used.entry(b).or_default().push(part);
            }
        }
        let mut over: BTreeMap<String, Over> = (self.tops.iter())
            .map(|t| (t.clone(), Over::One(t.clone())))
            .collect();
        let mut moved: Vec<&str> = self.tops.iter().map(String::as_str).collect();
        while let Some(p) = moved.pop() {
            let from = over[p].clone();
            for part in used.get(p).into_iter().flatten() {
                let to = match over.get(*part) {
                    None => from.clone(),
                    Some(now) if *now == from || *now == Over::More => continue,
                    Some(_) => Over::More,
                };
                over.insert((*part).to_owned(), to);
                moved.push(part);
            }
        }
        over
    }

    /// The project's top assemblies: those nothing uses.
    pub fn tops(&self) -> &[String] {
        &self.tops
    }

    /// What is above `open`. `came` is the way the person came to it, the
    /// first step first, and is kept while each step still uses the next.
    /// Above that, it is walked up while exactly one thing uses each step.
    pub fn above(&self, open: &str, came: Option<&[String]>) -> Above {
        if !self.known || !self.parts.contains_key(open) {
            return Above::Unknown;
        }
        let mut path: Vec<String> = came
            .filter(|c| self.leads(c, open))
            .unwrap_or_default()
            .to_vec();
        let mut seen: BTreeSet<String> = path.iter().cloned().collect();
        seen.insert(open.to_owned());
        // From the bottom up, so that a long path isn't shifted each step.
        path.reverse();
        loop {
            let at = path.last().map_or(open, String::as_str);
            match self.by(at) {
                [] => break,
                [one] if seen.contains(one) => break,
                [one] => {
                    seen.insert(one.clone());
                    path.push(one.clone());
                }
                by => {
                    let top = match self.over.get(at) {
                        Some(Over::One(t)) => Some(t.clone()),
                        _ => None,
                    };
                    let by = by.to_vec();
                    path.reverse();
                    let below = path;
                    return Above::Several { top, by, below };
                }
            }
        }
        let assemblies = self.parts.values().any(|a| *a);
        if path.is_empty() && assemblies && !self.parts[open] {
            return Above::Unused;
        }
        path.reverse();
        Above::Path(path)
    }

    fn by(&self, part: &str) -> &[String] {
        self.users.get(part).map_or(&[], Vec::as_slice)
    }

    /// Whether `way` still leads down to `open`, each step once.
    fn leads(&self, way: &[String], open: &str) -> bool {
        let next = way.iter().skip(1).map(String::as_str).chain([open]);
        let mut seen = BTreeSet::from([open]);
        way.iter()
            .zip(next)
            .all(|(a, b)| seen.insert(a) && self.by(b).binary_search(a).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `name:` is an assembly, `name` a part; then what it uses.
    fn uses(parts: &[(&'static str, &[&'static str])]) -> Uses {
        Uses::new(parts.iter().map(|(id, used)| {
            let used = Some(used.iter().copied());
            (id.trim_end_matches(':'), id.ends_with(':'), used)
        }))
    }

    fn lamp() -> Uses {
        uses(&[
            ("lamp:", &["base", "arm", "head"]),
            ("arm:", &["tube", "screw"]),
            ("head:", &["shade", "socket"]),
            ("socket:", &["screw", "ring"]),
            ("base", &[]),
            ("tube", &[]),
            ("shade", &[]),
            ("ring", &[]),
            ("screw", &[]),
            ("jig", &[]),
        ])
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    fn path(v: &[&str]) -> Above {
        Above::Path(names(v))
    }

    fn several(top: Option<&str>, by: &[&str], below: &[&str]) -> Above {
        Above::Several {
            top: top.map(str::to_owned),
            by: names(by),
            below: names(below),
        }
    }

    #[test]
    fn the_only_way_down_is_the_path() {
        let u = lamp();
        assert_eq!(u.above("ring", None), path(&["lamp", "head", "socket"]));
        assert_eq!(u.above("lamp", None), path(&[]), "a top");
        assert_eq!(u.tops(), names(&["lamp"]));
    }

    #[test]
    fn several_ways_are_said_and_not_guessed() {
        let u = lamp();
        let two = several(Some("lamp"), &["arm", "socket"], &[]);
        assert_eq!(u.above("screw", None), two);
    }

    /// One thing uses it, but that is used in two: the fork is where it
    /// is, never "used in 1 place".
    #[test]
    fn several_ways_further_up_keep_the_steps_below() {
        let u = uses(&[
            ("top:", &["a", "b"]),
            ("a:", &["sub"]),
            ("b:", &["sub"]),
            ("sub:", &["pin"]),
            ("pin", &[]),
        ]);
        let fork = several(Some("top"), &["a", "b"], &["sub"]);
        assert_eq!(u.above("pin", None), fork);
    }

    #[test]
    fn the_way_you_came_is_kept_until_an_edit_breaks_it() {
        let came = names(&["lamp", "head", "socket"]);
        assert_eq!(
            lamp().above("screw", Some(&came)),
            Above::Path(came.clone())
        );
        // The socket holds the screw no more: the arm is the only way.
        let edited = uses(&[
            ("lamp:", &["arm", "head"]),
            ("arm:", &["screw"]),
            ("head:", &["socket"]),
            ("socket:", &[]),
            ("screw", &[]),
        ]);
        let only = path(&["lamp", "arm"]);
        assert_eq!(edited.above("screw", Some(&came)), only);
    }

    /// Opened from Files, then down from there: what is over the first
    /// step is walked up as ever.
    #[test]
    fn a_way_that_starts_below_the_top_is_walked_up() {
        let came = names(&["socket"]);
        let whole = path(&["lamp", "head", "socket"]);
        assert_eq!(lamp().above("screw", Some(&came)), whole);
    }

    #[test]
    fn a_part_nothing_uses_says_so_only_beside_assemblies() {
        assert_eq!(lamp().above("jig", None), Above::Unused);
        let loose = uses(&[("jig", &[]), ("pin", &[])]);
        assert_eq!(loose.above("jig", None), path(&[]));
        assert!(loose.tops().is_empty());
    }

    #[test]
    fn two_tops_over_a_part_name_neither() {
        let u = uses(&[
            ("bench:", &["pin"]),
            ("lamp:", &["pin"]),
            ("spare:", &["nut"]),
            ("nut", &[]),
            ("pin", &[]),
        ]);
        assert_eq!(u.tops(), names(&["bench", "lamp", "spare"]));
        let either = several(None, &["bench", "lamp"], &[]);
        assert_eq!(u.above("pin", None), either);
        assert_eq!(u.above("nut", None), path(&["spare"]));
    }

    #[test]
    fn an_insert_is_a_use() {
        let u = uses(&[
            ("lamp:", &["bracket"]),
            ("bracket", &["boss"]),
            ("boss", &[]),
        ]);
        assert_eq!(u.above("boss", None), path(&["lamp", "bracket"]));
    }

    /// A damaged project's cycle ends the walk, and the tops over it.
    #[test]
    fn a_cycle_ends_the_walk() {
        let u = uses(&[("a:", &["b", "a"]), ("b:", &["a", "pin"]), ("pin", &[])]);
        assert!(u.tops().is_empty());
        assert_eq!(u.above("pin", None), path(&["a", "b"]));
        assert_eq!(u.above("a", None), path(&["b"]));
        let round = names(&["b", "a", "b"]);
        assert_eq!(u.above("pin", Some(&round)), path(&["a", "b"]));
    }

    #[test]
    fn an_older_daemon_says_nothing_of_it() {
        let none = None::<[&str; 0]>;
        let old = Uses::new([("lamp", true, none), ("pin", false, none)]);
        assert_eq!(old.above("pin", None), Above::Unknown);
        assert_eq!(Uses::default().above("pin", None), Above::Unknown);
        assert_eq!(lamp().above("gone", None), Above::Unknown);
    }
}
