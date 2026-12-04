//! Names a KiCad project gives, made ones ryueda takes: a net's or a
//! port's name is 1 to 128 characters, no white space, control or `/`,
//! and unique among its block's nets and ports.

use crate::conn::{name_ok, refdes_parts};
use crate::error::Code;
use crate::import::model::{self, Note};
use std::cmp::Ordering;
use std::collections::BTreeSet;

/// `(designator, pin)` in designator order (`R2` before `R10`), then
/// pin number order (`2` before `10`).
pub fn by_designator(a: &(String, String), b: &(String, String)) -> Ordering {
    let key = |(r, p): &(String, String)| {
        let (prefix, n, rest) = refdes_parts(r);
        let pn: u64 = p.parse().unwrap_or(u64::MAX);
        (prefix.to_owned(), n, rest.to_owned(), pn, p.clone())
    };
    key(a).cmp(&key(b))
}

/// `name` as ryueda takes it: white space, controls and `/` as `_`, cut
/// to 128 characters; empty as `_`.
pub fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() || c == '/' {
                '_'
            } else {
                c
            }
        })
        .take(128)
        .collect();
    if s.is_empty() { "_".to_owned() } else { s }
}

/// Every net's and port's name in `block` made one ryueda takes and
/// unique (ports first, then nets, each in key order; a clash takes
/// `_2`, `_3`), each change noted.
pub fn unique(file: &str, block: &mut model::Block, notes: &mut Vec<Note>) {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut fix = |name: &mut String, notes: &mut Vec<Note>| {
        let base = sanitize(name);
        let mut n = base.clone();
        let mut k = 2;
        while taken.contains(&n) {
            let suffix = format!("_{k}");
            let keep = 128 - suffix.len();
            n = format!("{}{suffix}", base.chars().take(keep).collect::<String>());
            k += 1;
        }
        if n != *name {
            notes.push(
                Note::warning(
                    Code::ImportRenamed,
                    file,
                    name,
                    "renamed to a name ryueda takes",
                )
                .with("to", &n),
            );
            *name = n.clone();
        }
        debug_assert!(name_ok(&n));
        taken.insert(n);
    };
    for p in block.ports.values_mut() {
        fix(&mut p.name, notes);
    }
    for n in block.nets.values_mut() {
        fix(&mut n.name, notes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::model::{Key, Net};

    #[test]
    fn designators_sort_by_their_numbers() {
        let mut v = vec![
            ("R10".to_owned(), "1".to_owned()),
            ("R2".to_owned(), "10".to_owned()),
            ("R2".to_owned(), "2".to_owned()),
            ("C1".to_owned(), "1".to_owned()),
        ];
        v.sort_by(by_designator);
        assert_eq!(v[0].0, "C1");
        assert_eq!((v[1].0.as_str(), v[1].1.as_str()), ("R2", "2"));
        assert_eq!(v[3].0, "R10");
    }

    #[test]
    fn names_are_made_ones_ryueda_takes_and_unique() {
        let mut b = model::Block::default();
        for (k, n) in [("a", "/x y"), ("b", "_x_y"), ("c", "")] {
            b.nets.insert(
                Key::new("net", k),
                Net {
                    name: n.into(),
                    ..Default::default()
                },
            );
        }
        let mut notes = Vec::new();
        unique("s.kicad_sch", &mut b, &mut notes);
        let names: Vec<&str> = b.nets.values().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["_x_y", "_x_y_2", "_"]);
        assert_eq!(notes.len(), 3);
        assert_eq!(sanitize(&"x".repeat(200)).len(), 128);
    }
}
