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
    /// How many of each part the top assemblies hold in all.
    totals: BTreeMap<String, u64>,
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
    /// From each part's ID, whether it is an assembly, and what it uses
    /// with how many of each.
    /// Without an assembly's uses (they haven't come, or the daemon is an
    /// older one) nothing is known.
    pub fn new<'a, U>(parts: impl IntoIterator<Item = (&'a str, bool, Option<U>)>) -> Uses
    where
        U: IntoIterator<Item = (&'a str, u64)>,
    {
        let mut u = Uses {
            known: true,
            ..Uses::default()
        };
        let mut counts: BTreeMap<&str, BTreeMap<&str, u64>> = BTreeMap::new();
        for (id, assembly, uses) in parts {
            u.parts.insert(id.to_owned(), assembly);
            u.known &= uses.is_some() || !assembly;
            for (used, n) in uses.into_iter().flatten().filter(|(p, _)| *p != id) {
                u.users.entry(used.to_owned()).or_default().push(id.into());
                let held = counts.entry(id).or_default().entry(used).or_default();
                *held = held.saturating_add(n);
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
        u.totals = u.count(&counts);
        u
    }

    /// How many of each part the tops hold, every way down to it added up:
    /// each part once, after all that uses it, so this is linear in the
    /// uses however many ways there are. What is in a loop or under one is
    /// never reached, and has none.
    fn count(&self, uses: &BTreeMap<&str, BTreeMap<&str, u64>>) -> BTreeMap<String, u64> {
        let mut waits: BTreeMap<&str, usize> = (self.users.iter())
            .map(|(part, by)| (part.as_str(), by.len()))
            .collect();
        // What nothing uses: a top counts once, a loose part not at all.
        let mut ready: Vec<(&str, u64)> = (self.parts.iter())
            .filter(|(id, _)| !self.users.contains_key(*id))
            .map(|(id, assembly)| (id.as_str(), u64::from(*assembly)))
            .collect();
        let mut held: BTreeMap<&str, u64> = BTreeMap::new();
        let mut totals = BTreeMap::new();
        while let Some((part, n)) = ready.pop() {
            for (used, each) in uses.get(part).into_iter().flatten() {
                let sum = held.entry(used).or_default();
                *sum = sum.saturating_add(n.saturating_mul(*each));
                let left = waits.get_mut(used).expect("what is used has users");
                *left -= 1;
                if *left == 0 {
                    ready.push((used, *sum));
                }
            }
            if n > 0 && self.users.contains_key(part) {
                totals.insert(part.to_owned(), n);
            }
        }
        totals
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

    /// How many of `part` the top assemblies hold in all: none for a top,
    /// for what no top holds, for what is in a loop or under one, and
    /// while an assembly's uses aren't known.
    pub fn total(&self, part: &str) -> Option<u64> {
        self.known.then(|| self.totals.get(part).copied())?
    }

    /// Whether anything uses `part`; `None` while that isn't known.
    pub fn used(&self, part: &str) -> Option<bool> {
        let listed = self.known && self.parts.contains_key(part);
        listed.then(|| self.users.contains_key(part))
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

    /// `name:` is an assembly, `name` a part; then what it uses, one of
    /// each.
    fn uses(parts: &[(&'static str, &[&'static str])]) -> Uses {
        Uses::new(parts.iter().map(|(id, used)| {
            let used = Some(used.iter().map(|p| (*p, 1)));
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
        let none = None::<[(&str, u64); 0]>;
        let old = Uses::new([("lamp", true, none), ("pin", false, none)]);
        assert_eq!(old.above("pin", None), Above::Unknown);
        assert_eq!((old.used("pin"), old.total("pin")), (None, None));
        assert_eq!(Uses::default().above("pin", None), Above::Unknown);
        assert_eq!(lamp().above("gone", None), Above::Unknown);
    }

    /// As `uses`, with how many of each.
    fn counted(parts: &[(&'static str, &[(&'static str, u64)])]) -> Uses {
        Uses::new(parts.iter().map(|(id, used)| {
            let used = Some(used.iter().copied());
            (id.trim_end_matches(':'), id.ends_with(':'), used)
        }))
    }

    #[test]
    fn counts_multiply_through_nested_assemblies() {
        let u = counted(&[
            ("lamp:", &[("head", 2), ("screw", 1)]),
            ("head:", &[("socket", 3), ("screw", 4)]),
            ("socket:", &[("screw", 5)]),
            ("screw", &[]),
            ("jig", &[("pin", 7)]),
            ("pin", &[]),
        ]);
        assert_eq!(u.total("head"), Some(2));
        assert_eq!(u.total("socket"), Some(6));
        assert_eq!(u.total("screw"), Some(1 + 2 * 4 + 6 * 5));
        assert_eq!(u.total("lamp"), None, "a top");
        assert_eq!(u.total("jig"), None, "nothing uses it");
        assert_eq!(u.total("pin"), None, "used, but under no top");
        assert_eq!(u.total("gone"), None);
        let used = ["lamp", "screw", "jig", "pin", "gone"].map(|p| u.used(p));
        let yes = Some(true);
        assert_eq!(used, [Some(false), yes, Some(false), yes, None]);
    }

    #[test]
    fn two_tops_add_up() {
        let u = counted(&[
            ("bench:", &[("pin", 4)]),
            ("lamp:", &[("pin", 5)]),
            ("loose", &[("pin", 9)]),
            ("pin", &[]),
        ]);
        assert_eq!(u.total("pin"), Some(9), "what is under no top adds none");
    }

    #[test]
    fn a_loop_has_no_total_and_ends() {
        let u = counted(&[
            ("lamp:", &[("a", 1), ("pin", 2), ("nut", 3)]),
            ("a:", &[("b", 1)]),
            ("b:", &[("a", 1), ("pin", 1)]),
            ("pin", &[]),
            ("nut", &[]),
        ]);
        assert_eq!([u.total("a"), u.total("b"), u.total("pin")], [None; 3]);
        assert_eq!(u.total("nut"), Some(3), "beside the loop");
    }

    #[test]
    fn a_total_too_large_stops_at_the_most() {
        let u = counted(&[
            ("lamp:", &[("box", u64::MAX / 2)]),
            ("box:", &[("pin", 3)]),
            ("pin", &[]),
        ]);
        assert_eq!(u.total("pin"), Some(u64::MAX));
    }

    /// Forty levels, each placing the next twice: 2^40 ways down.
    #[test]
    fn many_ways_down_take_one_pass() {
        let ids: Vec<String> = (0..=40).map(|i| format!("l{i}")).collect();
        let u = Uses::new(ids.iter().enumerate().map(|(i, id)| {
            let next = ids.get(i + 1).map(|n| (n.as_str(), 2));
            (id.as_str(), i < 40, Some(next))
        }));
        assert_eq!(u.total("l40"), Some(1 << 40));
    }
}
