//! `check`: every finding of the catalogue's files, numbers elsewhere,
//! links and BOMs followed on disk, and ryupdm's release findings.

use crate::error::{Code, Error, Result};
use crate::judge::Context;
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

pub const SCHEMA: u64 = 1;

/// The folders searched for other catalogues: `within`, then the
/// `pdm.dependents` preference.
pub fn elsewhere(within: &[String]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = within.iter().map(PathBuf::from).collect();
    if let Ok(p) = ryu_session::prefs::Preferences::<crate::Plm>::load()
        && let Some(list) = p.values.get("pdm.dependents").and_then(Value::as_array)
    {
        out.extend(list.iter().filter_map(Value::as_str).map(PathBuf::from));
    }
    out
}

/// What tells one fault from another across revisions: its code, the item
/// it names (else its file), and where in it.
type Key = (String, String, String);

/// The faults a base revision raised, by [`key`].
type Keys = std::collections::BTreeSet<Key>;

fn key(f: &crate::fault::Fault) -> Key {
    let d = &f.error.details;
    let s = |k: &str| d[k].as_str().unwrap_or("").to_owned();
    let at = if d["item"].is_string() {
        s("item")
    } else {
        s("path")
    };
    (
        json!(f.error.code).as_str().unwrap_or("").to_owned(),
        at,
        s("pointer"),
    )
}

/// The catalogue's faults at `rev`, by [`key`], and the commit `rev`
/// names; `None` for the faults when that commit holds no catalogue here.
fn base(
    session: &mut Session,
    rev: &str,
    within: &[String],
    day: &crate::day::Day,
) -> Result<(String, Option<Keys>)> {
    let (repo, _) = crate::release::history(session)?;
    let commit = crate::reps::commit_hex(repo.gix(), rev)?;
    let files: std::collections::BTreeMap<String, Vec<u8>> =
        ryupdm::history::files_for::<crate::Plm>(repo.gix(), &commit, repo.prefix())?;
    if !files.contains_key(crate::catalogue::MANIFEST) {
        return Ok((commit, None));
    }
    let cat = crate::load::Catalogue::load(&files)?;
    let cx = Context {
        elsewhere: elsewhere(within),
        here: Some(session.root().to_path_buf()),
    };
    let mut faults = crate::judge::all(&files, &cat, &cx);
    let mut reps = crate::bom::disk(session, within);
    let index = reps.index.clone();
    let others = crate::numbers::others(session.root(), &cx.elsewhere);
    faults.extend(crate::bom::findings(
        &cat,
        &index,
        &mut reps,
        &others,
        &crate::reps::At::Commit(commit.clone()),
    ));
    faults.extend(crate::documents::elsewhere(&cat, &others));
    if !cat.manifest.compliance.regulations.is_empty() {
        let world = crate::rollup::World::load(&cat, &others);
        let r = crate::rollup::of(&world, &mut reps, &crate::reps::At::Commit(commit.clone()));
        faults.extend(crate::rollup::findings(&cat, &r));
    }
    faults.extend(crate::compliance::evidence(&cat, day));
    Ok((commit, Some(faults.iter().map(key).collect())))
}

/// `{schema, faults, errors, warnings, release?, against?}`. With
/// `against`, each fault says whether it is `new` since that revision
/// (none there with its code, item and pointer), and `against` holds the
/// revision, its commit, and `diff` and `bom diff` from it to the working
/// files; `absent: true` instead when that commit has no catalogue here.
pub fn report(
    session: &mut Session,
    within: &[String],
    against: Option<&str>,
    day: &crate::day::Day,
) -> Result<Value> {
    let old = against.map(|r| base(session, r, within, day)).transpose()?;
    let cx = Context {
        elsewhere: elsewhere(within),
        here: Some(session.root().to_path_buf()),
    };
    let mut faults = crate::judge::all(&session.snapshot(), session.catalogue(), &cx);
    let mut reps = crate::bom::disk(session, within);
    let index = reps.index.clone();
    let others = crate::numbers::others(session.root(), &cx.elsewhere);
    faults.extend(crate::bom::findings(
        session.catalogue(),
        &index,
        &mut reps,
        &others,
        &crate::reps::At::Working,
    ));
    faults.extend(crate::documents::elsewhere(session.catalogue(), &others));
    let rolled = (!session
        .catalogue()
        .manifest
        .compliance
        .regulations
        .is_empty())
    .then(|| {
        let world = crate::rollup::World::load(session.catalogue(), &others);
        crate::rollup::of(&world, &mut reps, &crate::reps::At::Working)
    });
    if let Some(r) = &rolled {
        faults.extend(crate::rollup::findings(session.catalogue(), r));
    }
    faults.extend(crate::compliance::evidence(session.catalogue(), day));
    let compliance = rolled.as_ref().map(|r| {
        json!({
            "as_of": day.as_str(),
            "regulations": crate::rollup::counts(session.catalogue(), r),
        })
    });
    let release = crate::release::findings(session)?;
    let errors = faults.iter().filter(|f| f.is_error()).count()
        + release.iter().filter(|f| f["severity"] == "error").count();
    let warnings = faults.len() + release.len() - errors;
    // Built by moving: `json!` would copy every fault again. With
    // `against`, each fault says whether it is new since then.
    let listed: Vec<Value> = faults
        .into_iter()
        .map(|f| match &old {
            Some((_, was)) => {
                let new = was.as_ref().is_none_or(|w| !w.contains(&key(&f)));
                let mut v = f.into_json();
                v["new"] = json!(new);
                v
            }
            None => f.into_json(),
        })
        .collect();
    let mut r = Map::new();
    r.insert("errors".into(), json!(errors));
    r.insert("faults".into(), Value::Array(listed));
    r.insert("schema".into(), json!(SCHEMA));
    r.insert("warnings".into(), json!(warnings));
    let mut r = Value::Object(r);
    // Only when there are release findings, as ryueda's.
    if !release.is_empty() {
        r["release"] = Value::Array(release);
    }
    // Only when regulations are declared: other answers are unchanged.
    if let Some(c) = compliance {
        r["compliance"] = c;
    }
    if let (Some(rev), Some((commit, was))) = (against, &old) {
        r["against"] = match was {
            None => json!({"rev": rev, "commit": commit, "absent": true}),
            Some(_) => json!({
                "rev": rev,
                "commit": commit,
                "items": crate::diff::diff(session, Some(rev), None)?,
                "bom": crate::bom_diff::diff(session, None, Some(rev), None, within)?,
            }),
        };
    }
    Ok(r)
}

pub fn check(
    session: &mut Session,
    within: &[String],
    against: Option<&str>,
    day: &crate::day::Day,
) -> Result<Value> {
    let r = report(session, within, against, day)?;
    let (e, w) = (
        r["errors"].as_u64().unwrap_or(0),
        r["warnings"].as_u64().unwrap_or(0),
    );
    if e > 0 {
        // The report moved in, not copied by `with`.
        let mut err = Error::new(
            Code::CheckFailed,
            format!("check found {e} error(s) and {w} warning(s)"),
        );
        let mut details = Map::new();
        details.insert("report".into(), r);
        err.details = Value::Object(details);
        return Err(err);
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use serde_json::json;

    #[test]
    fn check_reports_errors_and_warnings() {
        let (_d, root) = catalogue();
        let ok = ask(
            &root,
            Request::Check {
                within: vec![],
                against: None,
                as_of: None,
            },
        )
        .unwrap();
        assert_eq!(
            (
                ok["errors"].clone(),
                ok["warnings"].clone(),
                ok["schema"].clone()
            ),
            (json!(0), json!(0), json!(1))
        );
        // A hand-written item with an undeclared class: check fails.
        let id = "0000000000001";
        std::fs::create_dir_all(root.join("items/00")).unwrap();
        std::fs::write(
            root.join(format!("items/00/{id}.json")),
            crate::canonical::to_string(
                &json!({"format": 1, "kind": "ryuplm.item", "number": "X-1", "class": "nope"}),
            ),
        )
        .unwrap();
        let e = ask(
            &root,
            Request::Check {
                within: vec![],
                against: None,
                as_of: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::CheckFailed);
        let r = &e.details["report"];
        assert_eq!(r["errors"], 1);
        assert_eq!(r["faults"][0]["code"], "item_class_unknown");
        assert_eq!(r["faults"][0]["severity"], "error");
    }

    #[test]
    fn check_judges_evidence_at_its_day_and_counts_statuses() {
        let (_d, root) = crate::complying::tests::declared();
        crate::complying::tests::declare_with_cert(&root, "A-1", "2026-06-30");
        let at = |d: &str| {
            ask(
                &root,
                Request::Check {
                    within: vec![],
                    against: None,
                    as_of: Some(d.into()),
                },
            )
            .unwrap()
        };
        let v = at("2026-01-01");
        assert_eq!(v["compliance"]["as_of"], "2026-01-01");
        assert_eq!(v["compliance"]["regulations"]["rohs"]["compliant"], 1);
        assert!(
            v["faults"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["code"] != "compliance_evidence_expired")
        );
        let v = at("2026-07-01");
        assert!(
            v["faults"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "compliance_evidence_expired"),
            "{v}"
        );
        let e = ask(
            &root,
            Request::Check {
                within: vec![],
                against: None,
                as_of: Some("July".into()),
            },
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["param"].clone()),
            (crate::error::Code::InvalidParam, json!("as_of"))
        );
    }
}
