//! The profiles a part is judged against. The built-in ones are files as
//! a project's own would be, embedded, and read by the same reader: the
//! only place a shop's limits are.

use crate::doc::mfg_profile::{self, LimitEntry, LimitValue, ProfileFile};
use crate::error::{Code, Error, Result};
use crate::expr::Expr;
use crate::mfg::formula;
use ryumfg::{Between, Limit, Table, Var};
use std::collections::BTreeMap;

/// The profile a part takes when none is named.
pub const GENERIC: &str = "generic";

/// The built-in profiles, the one to fall back on first.
const BUILT_IN: [(&str, &str); 2] = [
    (GENERIC, include_str!("profiles/generic.json")),
    ("jlccnc", include_str!("profiles/jlccnc.json")),
];

/// One limit of a check, ready to judge by.
#[derive(Clone, Debug)]
pub struct Entry {
    pub file: LimitEntry,
    pub limit: Limit,
    /// The profile it is from: the one asked for, or its base.
    pub profile: String,
}

/// A profile laid over its base.
#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    pub base: Option<String>,
    /// By process and check.
    pub limits: BTreeMap<(String, String), Vec<Entry>>,
}

/// The built-in profiles' names.
pub fn names() -> Vec<&'static str> {
    BUILT_IN.iter().map(|(n, _)| *n).collect()
}

/// A built-in profile's file; `invalid_param` listing those there are.
pub fn file(name: &str) -> Result<ProfileFile> {
    let (_, text) = BUILT_IN.iter().find(|(n, _)| *n == name).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!("no profile {name}: there is {}", names().join(", ")),
        )
        .with("param", "profile")
        .with("known", names())
    })?;
    ProfileFile::from_json(&crate::doc::canonical::parse(text)?)
}

/// The profile `name`: each check it has limits for, else its base's.
pub fn resolve(name: &str) -> Result<Profile> {
    let own = file(name)?;
    let under = own.base.as_ref().map(|b| resolve(b.as_str())).transpose()?;
    over(own, under)
}

/// `own` laid over its base: a check it names replaces the base's limits
/// for it. A value that can't be bounded is `invalid_document`.
pub fn over(own: ProfileFile, under: Option<Profile>) -> Result<Profile> {
    let name = own.name.to_string();
    let mut limits = under.map_or_else(BTreeMap::new, |p| p.limits);
    for (process, checks) in own.limits {
        for (check, entries) in checks {
            let at = format!("/limits/{process}/{check}");
            let mut lowered = Vec::with_capacity(entries.len());
            for (i, file) in entries.into_iter().enumerate() {
                lowered.push(Entry {
                    limit: value(&file.value, &format!("{at}/{i}/value"))?,
                    file,
                    profile: name.clone(),
                });
            }
            limits.insert((process.clone(), check), lowered);
        }
    }
    Ok(Profile {
        name,
        base: own.base.map(|b| b.to_string()),
        limits,
    })
}

/// A file's value as a limit; a formula it can't bound is
/// `invalid_document` at its place.
fn value(v: &LimitValue, at: &str) -> Result<Limit> {
    let one = |e: &Expr, at: String| {
        formula::limit(e.text()).map_err(|e| crate::doc::files::invalid(&at, &e.message))
    };
    Ok(match v {
        LimitValue::Formula(e) => one(e, at.to_owned())?,
        LimitValue::Table {
            by,
            next_up,
            rows,
            above,
        } => {
            let by = Var::ALL
                .into_iter()
                .find(|x| x.name() == by)
                .ok_or_else(|| {
                    let why = "a table is by depth, diameter, thickness or radius";
                    crate::doc::files::invalid(&format!("{at}/by"), why)
                })?;
            Limit::Table(Table {
                by,
                rows: rows
                    .iter()
                    .enumerate()
                    .map(|(i, (k, x))| {
                        let k = k.eval(&crate::expr::no_parameters)?.x;
                        let at = format!("{at}/rows/{i}/1");
                        Ok((k, x.as_ref().map(|x| one(x, at)).transpose()?))
                    })
                    .collect::<Result<_>>()?,
                between: if *next_up {
                    Between::NextUp
                } else {
                    Between::CannotSay
                },
                above: match above {
                    Some(a) => Some(Box::new(one(a, format!("{at}/above"))?)),
                    None => None,
                },
            })
        }
    })
}

/// ryumfg's side of the limit.
pub fn bound(b: mfg_profile::Bound) -> ryumfg::Bound {
    match b {
        mfg_profile::Bound::Min => ryumfg::Bound::Min,
        mfg_profile::Bound::Max => ryumfg::Bound::Max,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::canonical;
    use serde_json::{Value, json};

    #[test]
    fn the_built_ins_are_canonical_and_name_no_other_shop() {
        for (name, text) in BUILT_IN {
            let f = file(name).unwrap();
            assert_eq!(f.name.as_str(), name);
            assert_eq!(
                canonical::to_string(&f.to_json()),
                text.replace("\r\n", "\n"),
                "{name}"
            );
            assert!(["generic", "jlccnc", "jlc3dp"].contains(&name), "{name}");
            resolve(name).unwrap();
        }
        let e = resolve("acme").unwrap_err();
        assert_eq!(
            (e.code, &e.details["known"]),
            (Code::InvalidParam, &json!(names()))
        );
    }

    #[test]
    fn a_shop_takes_the_generic_limits_it_lacks() {
        let p = resolve("jlccnc").unwrap();
        let from = |c: &str| {
            p.limits[&("cnc".to_owned(), c.to_owned())][0]
                .profile
                .clone()
        };
        assert_eq!(
            [
                from("thread_depth"),
                from("hole_depth"),
                from("drill_diameter")
            ],
            ["jlccnc", "generic", "generic"]
        );
    }

    /// SendCutSend asks for a fifth of the depth and never less than a
    /// sixteenth of an inch: they meet at 7.9375 mm. JLCCNC steps at 3 mm.
    #[test]
    fn corner_radii_are_what_the_pages_ask() {
        for (name, by) in [
            (
                "generic",
                [(5.0, 1.5875), (7.9375, 1.5875), (8.0, 1.6), (20.0, 4.0)],
            ),
            ("jlccnc", [(1.0, 0.5), (3.0, 0.5), (3.1, 0.81), (20.0, 2.5)]),
        ] {
            let p = resolve(name).unwrap();
            let l = &p.limits[&("cnc".to_owned(), "inner_corner_radius".to_owned())][0];
            assert_eq!(l.profile, name);
            for (depth, radius) in by {
                let v = ryumfg::Vars::default()
                    .with(Var::Depth, ryukei::interval::Interval::point(depth * 1e-3));
                let r = l.limit.at(&v).unwrap();
                assert!(
                    (r.lo() - radius * 1e-3).abs() < 1e-12 && r.hi() - r.lo() < 1e-12,
                    "{name} {depth}: {r:?}"
                );
            }
        }
        // No page of JLCCNC's gives a slot's width.
        let p = resolve("jlccnc").unwrap();
        let l = &p.limits[&("cnc".to_owned(), "slot_width".to_owned())][0];
        assert_eq!(
            (l.profile.as_str(), l.file.level.as_str()),
            ("generic", "advised")
        );
    }

    /// Every built-in limit is the catalogue's: value, level, page, date.
    #[test]
    fn no_limit_ships_without_its_catalogue_row() {
        let c: Value =
            serde_json::from_str(include_str!("../../../ryumfg/catalogue.json")).unwrap();
        for (name, _) in BUILT_IN {
            for (process, checks) in file(name).unwrap().limits {
                for (check, entries) in checks {
                    // The spike called the depth rule by its ratio.
                    let row = if check == "hole_depth" {
                        "hole_depth_ratio"
                    } else {
                        &check
                    };
                    let row = c["checks"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["process"] == *process && r["check"] == *row)
                        .unwrap_or_else(|| panic!("no {process}/{check}"));
                    let want: Vec<Value> = row["limits"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|l| l["profile"] == name)
                        .cloned()
                        .map(|mut l| {
                            l.as_object_mut().unwrap().remove("profile");
                            l
                        })
                        .collect();
                    let got: Vec<Value> = entries.iter().map(LimitEntry::to_json).collect();
                    assert_eq!(got, want, "{name}: {process}/{check}");
                }
            }
        }
    }

    #[test]
    fn a_table_is_read_as_one() {
        let v = json!({"by": "thickness", "between": "next_up", "above": "2 * thickness",
                       "rows": [["1 mm", "3 mm"], ["2 mm", null]]});
        let f = |v: Value| {
            let l = json!({"bound": "min", "level": "least", "read": "2027-01-05", "source": "x", "value": v});
            let p = json!({"format": 1, "kind": mfg_profile::KIND, "name": "p", "limits": {"cnc": {"slot_width": [l]}}});
            ProfileFile::from_json(&p).unwrap().limits["cnc"]["slot_width"][0]
                .value
                .clone()
        };
        let Limit::Table(t) = value(&f(v.clone()), "").unwrap() else {
            panic!()
        };
        assert_eq!(
            (t.by, t.between, t.rows.len()),
            (Var::Thickness, Between::NextUp, 2)
        );
        assert!(t.rows[1].1.is_none() && t.above.is_some());
        for (at, x) in [
            ("/by", json!("width")),
            ("/rows/0/1", json!("depth * depth")),
            ("/above", json!("1")),
        ] {
            let mut v = v.clone();
            *v.pointer_mut(at).unwrap() = x;
            assert_eq!(value(&f(v), "").unwrap_err().details["pointer"], at);
        }
    }
}
