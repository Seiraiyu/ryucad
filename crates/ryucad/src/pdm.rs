//! ryupdm through the protocol: the project's PDM settings and its parts'
//! properties (with each part's release state; releases themselves are
//! [`crate::release`]'s). Writes are checked against the whole project first: one
//! that would give any part a fault it doesn't have now (an unknown or
//! ill-fitting property, a number off the pattern or already taken) is
//! refused with that fault, unless a settings change is forced.
//!
//! The first PDM write gives the project its ID, in the same logged
//! change.

use crate::activity::Files;
use crate::doc::canonical;
use crate::doc::files::Manifest;
use crate::doc::id::{Id, ProjectId};
use crate::doc::project::{MANIFEST, PDM_CONFIG, properties_path};
use crate::error::{Code, Error, Result};
use crate::part::{check_revision, part_id};
use crate::session::Session;
use ryupdm::config::{CORE, Config, Decl, Pattern, Scheme, branch_name, declare_name};
use ryupdm::props::{self, Pdm, Properties};
use serde_json::{Map, Value, json};
use std::path::Path;

pub use crate::doc::project::RELEASES;

/// Whether any release record exists: from then on, the revision scheme
/// can't change.
pub(crate) fn released(root: &Path) -> bool {
    std::fs::read_dir(root.join(RELEASES))
        .map(|mut it| it.any(|e| e.is_ok_and(|e| has_files(&e.path()))))
        .unwrap_or(false)
}

/// Whether the folder `dir` holds a file, at any depth.
fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut it| {
        it.any(|e| {
            e.is_ok_and(|e| {
                let p = e.path();
                p.is_file() || (p.is_dir() && has_files(&p))
            })
        })
    })
}

/// Refuses a part ID that a release record names: its stable names, and
/// its releases, are another part's.
pub fn check_not_retired(root: &Path, part: &Id) -> Result<()> {
    if has_files(&root.join(RELEASES).join(part.as_str())) {
        return Err(Error::new(
            Code::PartIdRetired,
            format!(
                "part ID {part} was released before ({RELEASES}/{part}/ names it), so it can't be used again"
            ),
        )
        .with("part", part));
    }
    Ok(())
}

/// The project's ID, written into the manifest first if it has none.
pub(crate) fn ensure_id(session: &mut Session) -> Result<ProjectId> {
    let manifest = &session.project().manifest;
    if let Some(id) = &manifest.project {
        return Ok(id.clone());
    }
    let id = ryupdm::new_project_id()?;
    let m = Manifest {
        project: Some(id.clone()),
        ..manifest.clone()
    };
    session.write_json(&session.root().join(MANIFEST), &m.to_json())?;
    Ok(id)
}

/// A fault's identity, to tell faults a write adds from those it finds.
fn key(e: &Error) -> (Code, Value, Value) {
    (
        e.code,
        e.details.get("part").cloned().unwrap_or_default(),
        e.details.get("property").cloned().unwrap_or_default(),
    )
}

/// The faults the project's properties would have with `files` that they
/// don't have with the session's files.
fn added_faults(session: &Session, files: &Files) -> Vec<Error> {
    let before: Vec<_> = Pdm::read(&session.files(), session.project())
        .faults()
        .iter()
        .map(key)
        .collect();
    Pdm::read(files, session.project())
        .faults()
        .into_iter()
        .filter(|e| !before.contains(&key(e)))
        .collect()
}

/// `pdm.config`: the settings with their defaults filled in, whether the
/// project has `ryupdm.json` yet, its ID, and the revision writes guard.
pub fn config(session: &Session) -> Result<Value> {
    let files = session.snapshot();
    let c = Config::read(&files)?;
    let core: Map<String, Value> = CORE
        .iter()
        .filter(|n| c.is_core(n))
        .map(|n| {
            (
                (*n).to_owned(),
                ryupdm::config::core(n).expect("core").to_json(),
            )
        })
        .collect();
    let custom: Map<String, Value> = c
        .properties
        .iter()
        .map(|(n, d)| (n.clone(), d.to_json()))
        .collect();
    Ok(json!({
        "configured": files.contains_key(PDM_CONFIG),
        "project": session.project().manifest.project,
        "revisions": c.revisions.as_str(),
        "release_branch": c.release_branch,
        "pattern": c.pattern.as_ref().map(Pattern::text),
        "core": core,
        "properties": custom,
        "approvals": c.approvals.as_ref().map(ryupdm::approvals::Approvals::to_json),
        "dependencies": {"bump": c.bump.as_str()},
        "packages": {"formats": c.package_formats().iter().map(|f| f.as_str()).collect::<Vec<_>>(),
                     "default": c.packages.is_none()},
        "project_revision": session.project_revision()?,
    }))
}

/// Writes the settings (and the project's ID, if it has none) and reloads.
fn save_config(session: &mut Session, c: &Config) -> Result<()> {
    ensure_id(session)?;
    session.write_json(&session.root().join(PDM_CONFIG), &c.to_json())?;
    session.reload()
}

/// `pdm.init`: gives the project its ID and the default settings, keeping
/// any it already has.
pub fn init(session: &mut Session) -> Result<Value> {
    let files = session.snapshot();
    if session.project().manifest.project.is_none() || !files.contains_key(PDM_CONFIG) {
        let c = Config::read(&files)?;
        save_config(session, &c)?;
    }
    config(session)
}

/// `pdm.new_id`: gives a copied project an ID of its own, so it can be
/// released and depended on apart from the project it was copied from:
/// a fresh random ID, and `forked_from` naming the old one and the commit
/// `HEAD` is at. Records naming the old ID stay, read as the upstream's
/// history (inherited). Refused outside a repository (`not_a_git_repo`),
/// before the first commit (`rev_not_found`), and when the project has no
/// ID yet (`project_id_missing`: it has nothing to fork from). Guarded by
/// the project revision.
pub fn new_id(session: &mut Session, expected: Option<&str>) -> Result<Value> {
    session.check_project_revision(expected)?;
    let repo = crate::git::repo(session.root())?;
    let manifest = session.project().manifest.clone();
    let Some(old) = manifest.project.clone() else {
        return Err(Error::new(
            Code::ProjectIdMissing,
            "the project has no ID yet, so it has nothing to fork from: `ryucad pdm init` gives it one",
        ));
    };
    let Some(commit) = repo.head_commit() else {
        return Err(Error::new(
            Code::RevNotFound,
            "HEAD names no commit yet: commit the copy before giving it an ID of its own",
        )
        .with("rev", "HEAD"));
    };
    let id = ryupdm::new_project_id()?;
    let m = Manifest {
        project: Some(id.clone()),
        forked_from: Some(crate::doc::deps::ForkedFrom {
            project: old.clone(),
            commit: commit.clone(),
        }),
        ..manifest
    };
    session.write_json(&session.root().join(MANIFEST), &m.to_json())?;
    session.reload()?;
    Ok(json!({
        "project": id,
        "forked_from": {"project": old, "commit": commit},
        "project_revision": session.project_revision()?,
    }))
}

/// What `pdm.configure` changes; what it leaves out stays.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub revisions: Option<String>,
    pub release_branch: Option<String>,
    /// A part number pattern, or `""` for none.
    pub pattern: Option<String>,
    /// Declarations by name; `null` removes one.
    pub properties: Map<String, Value>,
    /// `approvals` whole, or `false` to remove them.
    pub approvals: Option<Value>,
    /// `none` or `pr`: what the hosted service does about newer releases
    /// of what this project places.
    pub bump: Option<String>,
    /// What a release's package holds (`packages.formats`, design 436):
    /// the formats by name, or an empty list for the default.
    pub package_formats: Option<Vec<String>>,
    /// Write even if parts' properties stop fitting.
    pub force: bool,
}

/// `pdm.configure`: changes the settings, guarded by the project revision.
pub fn configure(session: &mut Session, change: Change, expected: Option<&str>) -> Result<Value> {
    session.check_project_revision(expected)?;
    if change.revisions.is_none()
        && change.release_branch.is_none()
        && change.pattern.is_none()
        && change.properties.is_empty()
        && change.approvals.is_none()
        && change.bump.is_none()
        && change.package_formats.is_none()
    {
        return Err(Error::new(
            Code::Usage,
            "give at least one change: revisions, release_branch, pattern, approvals, bump or a property",
        ));
    }
    let mut files = session.snapshot();
    let mut c = Config::read(&files)?;
    if let Some(r) = &change.revisions {
        let scheme = Scheme::parse(r).ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!("revisions {r:?}: use letters, numeric or numeric2"),
            )
            .with("param", "revisions")
        })?;
        if scheme != c.revisions && released(session.root()) {
            return Err(Error::new(
                Code::RevisionSchemeLocked,
                format!(
                    "parts have been released with {} labels, so the scheme can't change",
                    c.revisions.as_str()
                ),
            )
            .with("revisions", c.revisions.as_str()));
        }
        c.revisions = scheme;
    }
    if let Some(b) = &change.release_branch {
        if !branch_name(b) {
            return Err(Error::new(
                Code::InvalidParam,
                format!("release branch {b:?} isn't a branch name Git accepts"),
            )
            .with("param", "release_branch"));
        }
        c.release_branch = b.clone();
    }
    if let Some(p) = &change.pattern {
        c.pattern = match p.as_str() {
            "" => None,
            p => Some(Pattern::new(p)?),
        };
    }
    for (name, v) in &change.properties {
        let at = format!("/properties/{name}");
        if v.is_null() {
            if c.properties.remove(name).is_none() {
                return Err(Error::new(
                    Code::NotFound,
                    format!("no custom property {name} is declared"),
                )
                .with("property", name));
            }
            ryupdm::props::removable::<ryupdm::cad::Cad>(&files, name)?;
            continue;
        }
        declare_name(&c, name, &at)?;
        c.properties.insert(name.clone(), Decl::from_json(v, &at)?);
    }
    if let Some(a) = &change.approvals {
        c.approvals = match a {
            Value::Bool(false) => None,
            v => {
                let a = ryupdm::approvals::Approvals::from_json_in(v, "/approvals", "ryucad")?;
                // Teams are the repository owner's: refused here where the
                // clone's origin says who that is, and by the service always.
                if let Some((owner, _)) = crate::git::Repo::open(session.root())
                    .ok()
                    .flatten()
                    .and_then(|r| r.origin_url())
                    .as_deref()
                    .and_then(crate::git::github_repo)
                {
                    a.check_owner(&owner, "/approvals")?;
                }
                Some(a)
            }
        };
    }
    if let Some(f) = &change.package_formats {
        c.packages = match f.is_empty() {
            true => None,
            false => Some(ryupdm::package::formats_from(
                &json!(f),
                "/package_formats",
            )?),
        };
    }
    if let Some(b) = &change.bump {
        c.bump = ryupdm::config::Bump::parse(b).ok_or_else(|| {
            Error::new(Code::InvalidParam, format!("bump {b:?}: use none or pr"))
                .with("param", "bump")
        })?;
    }
    files.insert(
        PDM_CONFIG.to_owned(),
        canonical::to_string(&c.to_json()).into_bytes().into(),
    );
    let added = added_faults(session, &files);
    if let (false, Some(first)) = (change.force, added.first()) {
        let mut e = first.clone();
        e.message = format!(
            "{}; change those parts first, or pass force to write it anyway",
            e.message
        );
        return Err(e.with("faults", &added));
    }
    save_config(session, &c)?;
    config(session)
}

/// `props.get`: every core and declared property, set or not, with its
/// declaration, value as written and faults; then any set but unknown;
/// and `file`, the attributes its imported STEP files give it that no
/// declared property takes (design 448, plan 24.C), read-only.
pub fn get(session: &mut Session, part: &str) -> Result<Value> {
    let id = part_id(part)?;
    let p = session.project().part(&id)?;
    let pdm = Pdm::read(&session.files(), session.project());
    let c = pdm.config?;
    let pp = &pdm.parts[&id];
    let file = pp.file.clone()?;
    let faults_of = |name: &str| -> Vec<&Error> {
        pp.faults
            .iter()
            .filter(|e| e.details["property"] == name)
            .collect()
    };
    let mut list: Vec<Value> = c
        .decls()
        .into_iter()
        .map(|(name, decl)| {
            let mut v = json!({"name": name, "core": c.is_core(&name),
                               "declaration": decl.to_json(), "faults": faults_of(&name)});
            if let Some(x) = file.values.get(&name) {
                v["value"] = x.clone();
            }
            v
        })
        .collect();
    list.extend(
        file.values
            .iter()
            .filter(|(n, _)| c.decl(n).is_none())
            .map(|(name, x)| {
                json!({"name": name, "core": false, "declaration": null, "value": x,
                       "faults": faults_of(name)})
            }),
    );
    let file_props = crate::file_props::of_part(session.project(), &id, Some(&c));
    Ok(
        json!({"part": id, "revision": p.revision, "properties": list, "faults": pp.faults,
              "file": file_props, "state": crate::release::state_of(session, &id)}),
    )
}

/// `props.set`: sets properties, or clears those given as `null`, as one
/// change. Text is read as each property's type (`"3"` as a whole number).
pub fn set(
    session: &mut Session,
    part: &str,
    values: Map<String, Value>,
    expected: Option<&str>,
) -> Result<Value> {
    let id = part_id(part)?;
    check_revision(session.project().part(&id)?, expected)?;
    if values.is_empty() {
        return Err(Error::new(
            Code::Usage,
            "give at least one property: NAME=VALUE, or NAME= to clear it",
        ));
    }
    let mut files = session.snapshot();
    let c = Config::read(&files)?;
    let mut file: Properties = props::read(&files, &id)?;
    for (name, v) in values {
        if v.is_null() {
            file.values.remove(&name);
            continue;
        }
        let v = match c.decl(&name) {
            Some(d) => props::coerce(&d, v),
            None => v,
        };
        file.values.insert(name, v);
    }
    // The name just set may be the project's own.
    let file = Properties::of(file.values, &c);
    let at = props::path(&id);
    match file.values.is_empty() {
        true => files.remove(&at),
        false => files.insert(
            at,
            canonical::to_string(&file.to_json()).into_bytes().into(),
        ),
    };
    // A duplicate number is reported on both parts: say it of this one.
    let added = added_faults(session, &files);
    if let Some(e) = added
        .iter()
        .find(|e| e.details["part"] == id.as_str())
        .or(added.first())
    {
        return Err(e.clone());
    }
    ensure_id(session)?;
    let path = properties_path(session.root(), &id);
    if file.values.is_empty() {
        session.remove_file(&path)?;
    } else {
        session.write_json(&path, &file.to_json())?;
    }
    session.reload()?;
    get(session, part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{call, fresh};

    fn with_parts() -> (tempfile::TempDir, Session) {
        let (dir, mut s) = fresh();
        for p in ["a", "b"] {
            call(&mut s, "part.create", json!({"part": p})).unwrap();
        }
        (dir, s)
    }

    fn value(v: &Value, name: &str) -> Value {
        v["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .map(|p| p.get("value").cloned().unwrap_or_default())
            .unwrap()
    }

    #[test]
    fn init_gives_the_project_an_id_and_settings_once() {
        let (dir, mut s) = fresh();
        let c = call(&mut s, "pdm.config", json!({})).unwrap();
        assert_eq!(
            (&c["configured"], &c["project"]),
            (&json!(false), &Value::Null)
        );
        assert_eq!(c["revisions"], "letters");
        assert_eq!(c["core"]["number"]["required"], true);
        let c = call(&mut s, "pdm.init", json!({})).unwrap();
        assert_eq!(c["configured"], true);
        let id = c["project"].as_str().unwrap().to_owned();
        assert_eq!(id.len(), 32);
        let manifest = std::fs::read_to_string(dir.path().join(MANIFEST)).unwrap();
        assert!(manifest.contains(&id) && manifest.contains("\"format\": 2"));
        assert!(dir.path().join(PDM_CONFIG).is_file());
        // Again: nothing changes.
        assert_eq!(call(&mut s, "pdm.init", json!({})).unwrap()["project"], id);
    }

    /// #2261: a project that declared `role` before it was core keeps it:
    /// set, listed and written as its own, and not undeclared in use.
    #[test]
    fn a_projects_own_role_is_set_and_isnt_undeclared_while_used() {
        let (dir, mut s) = fresh();
        call(&mut s, "part.create", json!({"part": "p"})).unwrap();
        let declare = json!({"properties": {"role": {"type": "string"}}});
        let e = call(&mut s, "pdm.configure", declare).unwrap_err();
        assert_eq!(e.code, Code::PropertyInvalid);
        crate::doc::project::write_json(
            &dir.path().join(PDM_CONFIG),
            &json!({"format": 1, "kind": "ryupdm.config",
                    "properties": {"role": {"type": "string"}}}),
        )
        .unwrap();
        s.reload().unwrap();
        let c = call(&mut s, "pdm.config", json!({})).unwrap();
        assert_eq!(c["core"].get("role"), None);
        assert_eq!(c["properties"]["role"]["revising"], true);
        let v = call(
            &mut s,
            "props.set",
            json!({"part": "p", "properties": {"role": "left bracket"}}),
        )
        .unwrap();
        let of: Vec<&Value> = v["properties"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"] == "role")
            .collect();
        assert_eq!(of.len(), 1);
        assert_eq!(
            (&of[0]["core"], &of[0]["value"]),
            (&json!(false), &json!("left bracket"))
        );
        let written: Value = serde_json::from_slice(
            &std::fs::read(properties_path(dir.path(), &part_id("p").unwrap())).unwrap(),
        )
        .unwrap();
        assert_eq!(written["format"], 1);
        // Its declaration may change, and goes once nothing sets it.
        let change = json!({"properties": {"role": {"type": "text"}}});
        call(&mut s, "pdm.configure", change).unwrap();
        let undeclare = json!({"properties": {"role": null}});
        let e = call(&mut s, "pdm.configure", undeclare.clone()).unwrap_err();
        assert_eq!(e.code, Code::PropertyInvalid);
        assert_eq!(e.details["parts"], json!(["p"]));
        let clear = json!({"part": "p", "properties": {"role": null}});
        call(&mut s, "props.set", clear).unwrap();
        let c = call(&mut s, "pdm.configure", undeclare).unwrap();
        assert_eq!(c["core"]["role"]["type"], "enum");
        let ours = json!({"part": "p", "properties": {"role": "reference"}});
        call(&mut s, "props.set", ours).unwrap();
    }

    #[test]
    fn configure_changes_what_it_is_given() {
        let (_dir, mut s) = fresh();
        let rev = call(&mut s, "pdm.config", json!({})).unwrap()["project_revision"].clone();
        let c = call(
            &mut s,
            "pdm.configure",
            json!({"revisions": "numeric", "pattern": "\\d{3}-\\d{4}",
                   "properties": {"finish": {"type": "enum", "values": ["bare", "red"]}},
                   "expected_revision": rev}),
        )
        .unwrap();
        assert_eq!(
            (&c["revisions"], &c["pattern"]),
            (&json!("numeric"), &json!("\\d{3}-\\d{4}"))
        );
        assert_eq!(c["properties"]["finish"]["revising"], true);
        assert_eq!(c["project"].as_str().unwrap().len(), 32);
        let stale = call(
            &mut s,
            "pdm.configure",
            json!({"pattern": "", "expected_revision": rev}),
        )
        .unwrap_err();
        assert_eq!(stale.code, Code::Conflict);
        let c = call(
            &mut s,
            "pdm.configure",
            json!({"pattern": "", "properties": {"finish": null}}),
        )
        .unwrap();
        assert_eq!(
            (&c["pattern"], &c["properties"]),
            (&Value::Null, &json!({}))
        );
        for (change, code) in [
            (json!({}), Code::Usage),
            (json!({"revisions": "roman"}), Code::InvalidParam),
            (json!({"release_branch": "a b"}), Code::InvalidParam),
            (json!({"pattern": "("}), Code::InvalidParam),
            (
                json!({"properties": {"number": {"type": "string"}}}),
                Code::PropertyInvalid,
            ),
            (
                json!({"properties": {"f": {"type": "colour"}}}),
                Code::InvalidDocument,
            ),
            (json!({"properties": {"ghost": null}}), Code::NotFound),
        ] {
            assert_eq!(
                call(&mut s, "pdm.configure", change.clone())
                    .unwrap_err()
                    .code,
                code,
                "{change}"
            );
        }
    }

    #[test]
    fn the_scheme_is_locked_once_anything_is_released() {
        let (dir, mut s) = fresh();
        std::fs::create_dir_all(dir.path().join("releases/a")).unwrap();
        call(&mut s, "pdm.configure", json!({"revisions": "numeric"})).unwrap();
        std::fs::write(dir.path().join("releases/a/1.json"), "{}").unwrap();
        let e = call(&mut s, "pdm.configure", json!({"revisions": "letters"})).unwrap_err();
        assert_eq!(e.code, Code::RevisionSchemeLocked);
        // Setting it to what it is changes nothing, so it is allowed.
        call(&mut s, "pdm.configure", json!({"revisions": "numeric"})).unwrap();
    }

    #[test]
    fn properties_are_set_typed_and_cleared() {
        let (dir, mut s) = with_parts();
        call(
            &mut s,
            "pdm.configure",
            json!({"properties": {"count": {"type": "integer"}, "coated": {"type": "boolean"}}}),
        )
        .unwrap();
        let rev = call(&mut s, "part.list", json!({})).unwrap()["parts"][0]["revision"].clone();
        let v = call(
            &mut s,
            "props.set",
            json!({"part": "a", "properties": {"number": "100", "count": "3", "coated": "true",
                                                 "name": "Bracket"},
                   "expected_revision": rev}),
        )
        .unwrap();
        assert_eq!(value(&v, "number"), "100");
        assert_eq!(value(&v, "count"), 3);
        assert_eq!(value(&v, "coated"), true);
        assert_eq!(value(&v, "material"), Value::Null);
        assert_ne!(v["revision"], rev);
        let names: Vec<&str> = v["properties"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "number",
                "name",
                "description",
                "material",
                "uom",
                "make_buy",
                "amount",
                "role",
                "coated",
                "count"
            ]
        );
        let e = call(
            &mut s,
            "props.set",
            json!({"part": "a", "properties": {"x": 1}, "expected_revision": rev}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        let path = dir.path().join("parts/a/properties.json");
        assert!(canonical::is_canonical(
            &std::fs::read_to_string(&path).unwrap()
        ));
        call(
            &mut s,
            "props.set",
            json!({"part": "a", "properties": {"number": null, "count": null, "coated": null,
                                                 "name": null}}),
        )
        .unwrap();
        assert!(!path.exists() && dir.path().join("parts/a/part.json").is_file());
    }

    #[test]
    fn writes_that_add_faults_are_refused() {
        let (_dir, mut s) = with_parts();
        call(
            &mut s,
            "props.set",
            json!({"part": "a", "properties": {"number": "100-0001"}}),
        )
        .unwrap();
        for (props, code) in [
            (json!({"colour": "red"}), Code::PropertyUnknown),
            (json!({"uom": "litre"}), Code::PropertyInvalid),
            (json!({"number": "100-0001"}), Code::PartNumberDuplicate),
        ] {
            let e = call(
                &mut s,
                "props.set",
                json!({"part": "b", "properties": props}),
            )
            .unwrap_err();
            assert_eq!((e.code, &e.details["part"]), (code, &json!("b")), "{props}");
        }
        assert_eq!(
            call(&mut s, "props.set", json!({"part": "b", "properties": {}}))
                .unwrap_err()
                .code,
            Code::Usage
        );
        // A pattern that a number already breaks needs force.
        let e = call(&mut s, "pdm.configure", json!({"pattern": "[A-Z]+"})).unwrap_err();
        assert_eq!(
            (e.code, &e.details["part"]),
            (Code::PartNumberInvalid, &json!("a"))
        );
        assert_eq!(e.details["faults"].as_array().unwrap().len(), 1);
        call(
            &mut s,
            "pdm.configure",
            json!({"pattern": "[A-Z]+", "force": true}),
        )
        .unwrap();
        let v = call(&mut s, "props.get", json!({"part": "a"})).unwrap();
        assert_eq!(v["faults"][0]["code"], "part_number_invalid");
        // A part with a fault can still be written, as long as nothing new
        // breaks.
        call(
            &mut s,
            "props.set",
            json!({"part": "a", "properties": {"name": "A"}}),
        )
        .unwrap();
        // Removing a declaration a part uses needs force too.
        call(
            &mut s,
            "pdm.configure",
            json!({"properties": {"coat": {"type": "boolean"}}}),
        )
        .unwrap();
        call(
            &mut s,
            "props.set",
            json!({"part": "b", "properties": {"coat": "false"}}),
        )
        .unwrap();
        let e = call(
            &mut s,
            "pdm.configure",
            json!({"properties": {"coat": null}}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::PropertyUnknown);
        let e = call(
            &mut s,
            "pdm.configure",
            json!({"properties": {"coat": {"type": "integer"}}}),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::PropertyInvalid);
        let v = call(
            &mut s,
            "pdm.configure",
            json!({"properties": {"coat": null}, "force": true}),
        )
        .unwrap();
        assert_eq!(v["properties"], json!({}));
        let b = call(&mut s, "props.get", json!({"part": "b"})).unwrap();
        let coat = b["properties"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(
            (
                &coat["name"],
                &coat["declaration"],
                &coat["faults"][0]["code"]
            ),
            (&json!("coat"), &Value::Null, &json!("property_unknown"))
        );
    }

    #[test]
    fn a_retired_part_id_stays_retired() {
        let (dir, mut s) = fresh();
        std::fs::create_dir_all(dir.path().join("releases/old")).unwrap();
        call(&mut s, "part.create", json!({"part": "old"})).unwrap();
        call(&mut s, "part.delete", json!({"part": "old"})).unwrap();
        std::fs::write(dir.path().join("releases/old/A.json"), "{}").unwrap();
        let e = call(&mut s, "part.create", json!({"part": "old"})).unwrap_err();
        assert_eq!(
            (e.code, &e.details["part"]),
            (Code::PartIdRetired, &json!("old"))
        );
    }

    #[test]
    fn a_copy_takes_an_id_of_its_own_naming_where_it_came_from() {
        // In a repository, but no PDM write has given it an ID: nothing
        // to fork from.
        let (d, mut t) = fresh();
        crate::git::tests::git(d.path(), &["init", "-q", "-b", "main"]);
        crate::git::tests::git(d.path(), &["add", "."]);
        crate::git::tests::git(d.path(), &["commit", "-q", "-m", "start"]);
        let e = call(&mut t, "pdm.new_id", json!({})).unwrap_err();
        assert_eq!(e.code, Code::ProjectIdMissing);
        let (dir, mut s) = crate::release::tests::released_project();
        let old = s.project().manifest.project.clone().unwrap();
        let head = crate::git::repo(dir.path()).unwrap().head_commit().unwrap();
        let rev = call(&mut s, "pdm.config", json!({})).unwrap()["project_revision"].clone();
        let v = call(&mut s, "pdm.new_id", json!({"expected_revision": rev})).unwrap();
        let new = s.project().manifest.project.clone().unwrap();
        assert_ne!(new, old);
        assert_eq!(v["project"], json!(new));
        assert_eq!(v["forked_from"], json!({"project": old, "commit": head}));
        let f = s.project().manifest.forked_from.clone().unwrap();
        assert_eq!((f.project, f.commit), (old, head));
        // The revision it was asked against has moved on.
        let e = call(&mut s, "pdm.new_id", json!({"expected_revision": rev})).unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        // Outside a repository there is no commit to name.
        let (_d, mut t) = fresh();
        call(&mut t, "pdm.init", json!({})).unwrap();
        let e = call(&mut t, "pdm.new_id", json!({})).unwrap_err();
        assert_eq!(e.code, Code::NotAGitRepo);
    }

    #[test]
    fn approvals_are_configured_refused_and_removed() {
        let (dir, mut s) = fresh();
        let rules = json!({"rules": [{"count": 1, "from": ["alice", "bob"], "parts": ["*"]}]});
        let v = call(&mut s, "pdm.configure", json!({"approvals": rules})).unwrap();
        assert_eq!(v["approvals"], rules);
        let file = std::fs::read_to_string(dir.path().join("ryupdm.json")).unwrap();
        let file = crate::doc::canonical::parse(&file).unwrap();
        assert_eq!((&file["format"], &file["approvals"]), (&json!(2), &rules));
        // A bad rule is refused, pointing at it, and nothing is written.
        let e = call(
            &mut s,
            "pdm.configure",
            json!({"approvals": {"rules": [{"count": 3, "from": ["alice"], "parts": ["*"]}]}}),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::ApprovalRuleInvalid, Some("/approvals/rules/0/count"))
        );
        assert_eq!(config(&s).unwrap()["approvals"], rules);
        // `false` removes them; the file goes back to format 1.
        let v = call(&mut s, "pdm.configure", json!({"approvals": false})).unwrap();
        assert_eq!(v["approvals"], Value::Null);
        let file = std::fs::read_to_string(dir.path().join("ryupdm.json")).unwrap();
        assert_eq!(crate::doc::canonical::parse(&file).unwrap()["format"], 1);
        // A team is taken (format 3); one of another owner than the
        // origin's is refused.
        let team = json!({"rules": [{"count": 2, "from": ["@acme/qa", "alice"], "parts": ["*"]}]});
        let v = call(&mut s, "pdm.configure", json!({"approvals": team})).unwrap();
        assert_eq!(v["approvals"], team);
        let file = std::fs::read_to_string(dir.path().join("ryupdm.json")).unwrap();
        assert_eq!(crate::doc::canonical::parse(&file).unwrap()["format"], 3);
        let out = ryupdm::git_env::isolated()
            .args(["init", "-q"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(out.status.success());
        let out = ryupdm::git_env::isolated()
            .args([
                "remote",
                "add",
                "origin",
                "https://github.com/widgets/bracket.git",
            ])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(out.status.success());
        let e = call(&mut s, "pdm.configure", json!({"approvals": team})).unwrap_err();
        assert_eq!(
            (
                e.code,
                e.details["pointer"].as_str(),
                e.details["owner"].as_str()
            ),
            (
                Code::ApprovalRuleInvalid,
                Some("/approvals/rules/0/from/0"),
                Some("widgets")
            )
        );
        // Refused, the file is as it was.
        assert_eq!(config(&s).unwrap()["approvals"], team);
    }

    #[test]
    fn bumps_are_configured_and_turned_off() {
        let (dir, mut s) = fresh();
        assert_eq!(config(&s).unwrap()["dependencies"], json!({"bump": "none"}));
        let v = call(&mut s, "pdm.configure", json!({"bump": "pr"})).unwrap();
        assert_eq!(v["dependencies"], json!({"bump": "pr"}));
        let file = std::fs::read_to_string(dir.path().join("ryupdm.json")).unwrap();
        let file = crate::doc::canonical::parse(&file).unwrap();
        assert_eq!(
            (&file["format"], &file["dependencies"]),
            (&json!(2), &json!({"bump": "pr"}))
        );
        let e = call(&mut s, "pdm.configure", json!({"bump": "push"})).unwrap_err();
        assert_eq!(
            (e.code, &e.details["param"]),
            (Code::InvalidParam, &json!("bump"))
        );
        // none is the default: the file goes back to format 1.
        call(&mut s, "pdm.configure", json!({"bump": "none"})).unwrap();
        let file = std::fs::read_to_string(dir.path().join("ryupdm.json")).unwrap();
        let file = crate::doc::canonical::parse(&file).unwrap();
        assert_eq!(file["format"], 1);
        assert!(file.get("dependencies").is_none());
    }
}
