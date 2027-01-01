//! Release packages for a design project's parts (design 1035, plan
//! 14.E): what ryupdm's package core holds (design 436), built by the
//! commands an agent calls, over a session of the release's official
//! commit, so a package and a clone's rebuild are the same bytes.

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use ryupdm::package::{BuiltWith, Child, File, Format, Manifest, RECORD};
use ryupdm::product::PartKind;
use ryupdm::record::{Kind, Record, Records};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// ryueda's formats when the project names none (design 1035): a board
/// takes `fab` and `render`, a design `bom`, `assembly` and `schematic`.
/// ryupdm's, so the hosted service reads the same list.
pub const DEFAULT: [Format; 5] = Format::DEFAULT_EDA;

/// The formats `ryupdm.json` in `files` names, else ryueda's.
pub fn formats(files: &dyn ryu_doc::source::Source) -> Result<Vec<Format>> {
    let c = ryupdm::config::Config::read_in(files, super::NAME)?;
    Ok(c.packages.clone().unwrap_or_else(|| DEFAULT.to_vec()))
}

/// This build, as a package names it.
pub fn this_build() -> BuiltWith {
    BuiltWith {
        product: "ryueda",
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: env!("RYUEDA_COMMIT").to_owned(),
    }
}

/// The record of `part`'s release `label` (else its latest official
/// one), official in this clone: its label, official commit and bytes.
pub fn official(
    session: &mut Session,
    part: &Id,
    label: Option<&str>,
) -> Result<(String, String, Vec<u8>)> {
    let (repo, releases) = super::history(session)?;
    let label = match label {
        Some(l) => l.to_owned(),
        None => match ryupdm::state::derive_for::<crate::Eda>(
            &session.rooted(&session.snapshot()),
            part,
            &releases,
        )
        .status
        {
            ryupdm::state::Status::Released(l)
            | ryupdm::state::Status::Modified(l)
            | ryupdm::state::Status::Obsolete(l) => l,
            _ => {
                return Err(Error::new(
                    Code::LabelNotFound,
                    format!("{part} has no official release to package"),
                )
                .with("part", part));
            }
        },
    };
    let obsolete = format!("{}/{part}/{label}.obsolete.json", super::RELEASES);
    if releases.official.contains_key(&obsolete) {
        return Err(Error::new(
            Code::ReleaseObsolete,
            format!("{part} {label} is obsolete: obsolete releases have no package"),
        )
        .with("part", part)
        .with("label", &label));
    }
    let path = format!("{}/{part}/{label}.json", super::RELEASES);
    let Some(o) = releases.official.get(&path) else {
        let records = Records::read_in(&session.snapshot(), super::NAME)?;
        let known = records
            .of(part)
            .any(|e| e.label == label && e.kind == Kind::Release);
        return Err(if known {
            Error::new(
                Code::LabelNotOfficial,
                format!(
                    "{part} {label} is proposed, not official: only official releases are packaged"
                ),
            )
        } else {
            Error::new(
                Code::LabelNotFound,
                format!("{part} has no release {label}"),
            )
        }
        .with("part", part)
        .with("label", &label));
    };
    let bytes = repo
        .gix()
        .find_object(o.blob)
        .map_err(|e| Error::new(Code::Internal, format!("reading {path}: {e}")))?
        .data
        .clone();
    Ok((label, o.commit.clone(), bytes))
}

/// A session over a commit's files, written into a folder of its own:
/// the project at a depth that holds every alias (`../…`), gone on drop.
pub struct At {
    folder: PathBuf,
    session: Session,
    _dir: tempfile::TempDir,
}

impl At {
    /// The files of `commit` in the repository of the project at `root`,
    /// its pins resolved there.
    pub fn open(root: &Path, commit: &str) -> Result<At> {
        let r = crate::git::revision(root, commit)?;
        let depth = r
            .files
            .keys()
            .map(|p| p.split('/').take_while(|s| *s == "..").count())
            .max()
            .unwrap_or(0);
        let dir = tempfile::tempdir().map_err(|e| Error::io(Path::new("."), &e))?;
        let mut folder = dir.path().to_path_buf();
        for i in 0..depth {
            folder = folder.join(format!("d{i}"));
        }
        let folder = folder.join("project");
        for (path, bytes) in &r.files {
            let at = folder.join(path);
            if let Some(parent) = at.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
            }
            std::fs::write(&at, bytes).map_err(|e| Error::io(&at, &e))?;
        }
        // Its pins resolve in the project's own repository, at `root`: the
        // folder written here is in none, and a label resolves only in one
        // (#1413).
        let session = Session::open_with_pins(&folder, Box::new(crate::pin::Rooted::new(root)))?;
        Ok(At {
            folder,
            session,
            _dir: dir,
        })
    }

    /// The folder the project was written into.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The session over it.
    pub fn session(&mut self) -> &mut Session {
        &mut self.session
    }
}

/// A package built in memory.
#[derive(Debug)]
pub struct Built {
    pub manifest: Manifest,
    /// Its files, the record among them, in path order.
    pub files: Vec<(String, Vec<u8>)>,
}

impl Built {
    pub fn zip(&self) -> Result<Vec<u8>> {
        ryupdm::package::archive(&self.manifest, &self.files)
    }
}

/// One file that failed, as `package_failed` lists it.
fn failure(file: &str, e: &Error) -> Value {
    json!({"file": file, "code": e.code, "message": e.message, "details": e.details})
}

/// Builds the package of `part`'s release `label` (its latest official
/// one if `None`) in memory, from its official commit's files (design
/// 1035): a board's `fab` and `render`, a design's `bom`, `assembly`,
/// `schematic` and `children`. `built` names the ryueda that builds it;
/// `with_children` builds each board's package for its hash.
pub fn build(
    session: &mut Session,
    part: &Id,
    label: Option<&str>,
    formats: Option<&[Format]>,
    built: &BuiltWith,
    with_children: bool,
) -> Result<Built> {
    let (label, commit, record_bytes) = official(session, part, label)?;
    let record = std::str::from_utf8(&record_bytes)
        .ok()
        .and_then(|t| crate::canonical::parse(t).ok())
        .and_then(|v| Record::from_json(&v, Kind::Release).ok())
        .ok_or_else(|| {
            Error::new(
                Code::InvalidDocument,
                format!("{part} {label}'s record doesn't read"),
            )
        })?;
    let content = record
        .release()
        .map(|r| r.content.clone())
        .expect("a release record");
    let project = record.project().clone();
    let mut at = At::open(session.root(), &commit)?;
    let snap = at.session().snapshot();
    let formats = match formats {
        Some(f) => f.to_vec(),
        None => self::formats(&snap)?,
    };
    let unit = at.session().project().manifest.default_unit;
    let number = super::cmd::pdm_of(&snap, unit)
        .parts
        .get(part)
        .and_then(|pp| pp.effective())
        .and_then(|p| {
            p.values
                .get("number")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| part.to_string());
    let kind = super::kind_of(&snap, part)?;
    let mut files: Vec<(String, Vec<u8>)> = vec![(RECORD.to_owned(), record_bytes)];
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut children = Vec::new();
    match kind {
        PartKind::Board => board_files(
            at.session(),
            part,
            &formats,
            built,
            &mut files,
            &mut failures,
            &mut warnings,
        ),
        _ => design_files(
            &mut at,
            session,
            part,
            &formats,
            built,
            with_children,
            &project,
            &mut files,
            &mut failures,
            &mut warnings,
            &mut children,
        )?,
    }
    if !failures.is_empty() {
        return Err(Error::new(
            Code::PackageFailed,
            format!(
                "{part} {label} can't be packaged: {} file{} failed (nothing was written)",
                failures.len(),
                if failures.len() == 1 { "" } else { "s" }
            ),
        )
        .with("part", part)
        .with("label", &label)
        .with("failures", failures));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let record = blake3::hash(
        &files
            .iter()
            .find(|(p, _)| p == RECORD)
            .expect("the record")
            .1,
    )
    .to_hex()
    .to_string();
    let manifest = Manifest {
        built_with: built.clone(),
        children,
        commit,
        content,
        files: files.iter().map(|(p, d)| File::of(p, d)).collect(),
        label,
        number,
        formats,
        part: part.clone(),
        project,
        record,
        warnings,
    };
    Ok(Built { manifest, files })
}

/// The version of `release.package`'s and its verify's answers.
pub const SCHEMA: u64 = 1;

/// The answer describing `b`.
pub fn described(b: &Built) -> Value {
    let m = &b.manifest;
    let mut v = json!({
        "schema": SCHEMA,
        "part": m.part,
        "label": m.label,
        "number": m.number,
        "commit": m.commit,
        "key": m.key(),
        "hash": m.hash(),
        "built_with": m.built_with.to_json(),
        "file_name": m.file_name(),
        "files": m.files.iter().map(|f| json!({"path": f.path, "blake3": f.blake3, "size": f.size, "media_type": f.media_type})).collect::<Vec<_>>(),
        "children": m.children.iter().map(|c| json!({"part": c.part, "label": c.label, "project": c.project, "package": c.package})).collect::<Vec<_>>(),
    });
    if !m.warnings.is_empty() {
        v["warnings"] = json!(m.warnings);
    }
    v
}

/// `release.package`: `part`'s package built (its release `label`, else
/// its latest official one) and answered as the zip's bytes, its
/// manifest described. The CLI writes the zip, or unpacks it into a
/// folder; the daemon writes nothing of the user's.
pub fn package(
    session: &mut Session,
    part: &str,
    label: Option<&str>,
    formats: Option<&[String]>,
    with_children: bool,
    job: &ryu_session::job::Job,
) -> Result<crate::proto::Answer> {
    package_stamped(
        session,
        part,
        label,
        formats,
        with_children,
        job,
        &this_build(),
    )
}

/// [`package`] naming `built` as the ryueda that built it: the goldens
/// pin a package's bytes the same in every build.
pub fn package_stamped(
    session: &mut Session,
    part: &str,
    label: Option<&str>,
    formats: Option<&[String]>,
    with_children: bool,
    job: &ryu_session::job::Job,
    built: &BuiltWith,
) -> Result<crate::proto::Answer> {
    let part = Id::parse(part, "part")?;
    let formats = formats
        .map(|f| ryupdm::package::formats_from(&json!(f), "/formats"))
        .transpose()?;
    job.phase(ryu_session::job::Phase::Package);
    job.check()?;
    let b = build(
        session,
        &part,
        label,
        formats.as_deref(),
        built,
        with_children,
    )?;
    job.check()?;
    let zip = b.zip()?;
    Ok(crate::proto::Answer::bytes(
        described(&b),
        "application/zip",
        zip,
    ))
}

/// `package_invalid`, with the clause that failed.
fn invalid(c: &ryupdm::package::verify::Clause) -> Error {
    Error::new(
        Code::PackageInvalid,
        format!("the package doesn't verify: {}", c.text()),
    )
    .with("clause", c.name())
}

/// `release.package.verify`: the package at `file` (an absolute path)
/// judged against this clone: its files, its release, its package tag,
/// and with `rebuild` its bytes built again.
pub fn verify(
    session: &mut Session,
    file: &str,
    rebuild: bool,
    job: &ryu_session::job::Job,
) -> Result<Value> {
    use ryupdm::package::{self as pkg, attest, verify::Clause};
    let path = Path::new(file);
    if !path.is_absolute() {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{file} isn't an absolute path; the daemon has no folder of yours"),
        )
        .with("param", "file"));
    }
    let meta = std::fs::metadata(path).map_err(|e| Error::io(path, &e))?;
    if meta.len() > 4 << 30 {
        return Err(invalid(&Clause::Unreadable(
            "is larger than a package".into(),
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, &e))?;
    let (m, _) = pkg::verify::files(&bytes).map_err(|c| invalid(&c))?;
    let (repo, releases) = super::history(session)?;
    pkg::verify::release(repo.gix(), &releases, &m).map_err(|c| invalid(&c))?;
    let hash = m.hash();
    let release = format!("releases/{}/{}.json", m.part, m.label);
    let tag = attest::of_release(repo.gix(), &releases, repo.prefix(), &release, Some(&hash));
    let tag_name = releases.name(&attest::tag_key(&m.part, &m.label));
    let mut warnings = Vec::new();
    let mut v = json!({
        "schema": SCHEMA,
        "part": m.part,
        "label": m.label,
        "commit": m.commit,
        "hash": hash,
        "key": m.key(),
        "built_with": m.built_with.to_json(),
        "files": m.files.len(),
        "tag": {"name": tag_name, "status": tag.status()},
    });
    let verdict = match &tag {
        attest::Verdict::Attested { attestation, key } => {
            v["tag"]["key"] = json!(key);
            v["tag"]["signed_at"] = json!(attestation.signed_at);
            "verified"
        }
        attest::Verdict::Invalid(c) => return Err(invalid(&Clause::Tag(c.clone()))),
        attest::Verdict::Revoked { key, revoked } => {
            v["tag"]["key"] = json!(key);
            v["tag"]["revoked"] = json!(revoked);
            warnings.push(
                json!({"code": "package_attestation_revoked", "message": format!(
                "{tag_name} is signed by key {key}, revoked on {revoked}: it proves nothing")}),
            );
            "unattested"
        }
        attest::Verdict::Missing => {
            warnings.push(json!({"code": "package_unattested", "message": format!(
                "{tag_name} isn't here: fetch it with {}", ryupdm::check::FETCH_TAGS)}));
            "unattested"
        }
    };
    if rebuild {
        let this = this_build();
        if m.built_with != this {
            warnings.push(
                json!({"code": "package_built_with_other", "message": format!(
                "built with {} {} ({}), not this ryueda: rebuild with that release",
                m.built_with.product, m.built_with.version, m.built_with.commit)}),
            );
            v["rebuilt"] = json!(false);
        } else {
            job.phase(ryu_session::job::Phase::Package);
            job.check()?;
            let children = m.children.iter().any(|c| c.package.is_some());
            let again = build(
                session,
                &m.part,
                Some(&m.label),
                Some(&m.formats),
                &m.built_with,
                children,
            )?;
            if again.zip()? != bytes {
                let differs = again
                    .manifest
                    .files
                    .iter()
                    .find(|f| !m.files.contains(f))
                    .map_or_else(|| pkg::MANIFEST.to_owned(), |f| f.path.clone());
                return Err(invalid(&Clause::RebuildDiffers(differs)));
            }
            v["rebuilt"] = json!(true);
        }
    }
    v["verdict"] = json!(verdict);
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    Ok(v)
}

/// What `board export` warned of in its answer `v`, naming the board: a
/// rule its files may not follow (#2214).
fn export_warnings(board: &Id, v: &Value) -> Vec<Value> {
    let mut out = v["warnings"].as_array().cloned().unwrap_or_default();
    for w in &mut out {
        w["board"] = json!(board);
    }
    out
}

/// A board's files (design 1035): `fab/` (what `board export` writes,
/// refused whole on a DRC error) and `render/top.png`, `render/bottom.png`.
fn board_files(
    s: &mut Session,
    part: &Id,
    formats: &[Format],
    built: &BuiltWith,
    files: &mut Vec<(String, Vec<u8>)>,
    failures: &mut Vec<Value>,
    warnings: &mut Vec<Value>,
) {
    if formats.contains(&Format::Fab) {
        let gerber = ["gerber".to_owned()];
        let ask = crate::board::export::Ask {
            allow_errors: false,
            formats: &gerber,
            time_stamp: None,
            no_documents: false,
        };
        match crate::board::export::package(s, part.as_str(), &ask, &built.version) {
            Ok((v, blob)) => {
                warnings.extend(export_warnings(part, &v));
                for (f, c) in crate::board::export::contents(&v, &blob) {
                    // ryueda 20.E: the fabrication drawings only.
                    if f["function"] == "drawing" && f["type"] != "fabrication" {
                        continue;
                    }
                    let name = f["name"].as_str().unwrap_or_default();
                    files.push((format!("fab/{name}"), c.into_owned()));
                }
            }
            Err(e) => failures.push(failure("fab/", &e)),
        }
    }
    if formats.contains(&Format::Render) {
        for side in ["top", "bottom"] {
            let ask = crate::board::cmd::RenderAsk {
                layers: &[],
                side: Some(side),
                net: None,
                window: None,
                size: Some(1600),
                format: "png",
                marks: crate::board::cmd::Marks {
                    ratsnest: false,
                    findings: false,
                    comments: false,
                },
                compare: None,
                frame: None,
            };
            let file = format!("render/{side}.png");
            let whole = match s.project().boards.get(part) {
                Some(b) => crate::board::cmd::refuse_unreadable(s.project(), b),
                None => Ok(()),
            };
            match whole.and_then(|()| crate::board::cmd::render(s, part.as_str(), &ask)) {
                Ok(a) => files.push((file, a.binary.unwrap_or_default())),
                Err(e) => failures.push(failure(&file, &e)),
            }
        }
    }
}

/// A design's files (design 1035): `bom/flat.csv` and `bom/bom.json`,
/// each of its boards' assembly files in `assembly/<board>/` (a board
/// with DRC errors is a warning here: its own package holds its
/// fabrication), `schematic/<design>.pdf`, and its boards as children,
/// each with its package's hash when `with_children`.
#[allow(clippy::too_many_arguments)]
fn design_files(
    at: &mut At,
    session: &mut Session,
    part: &Id,
    formats: &[Format],
    built: &BuiltWith,
    with_children: bool,
    project: &crate::id::ProjectId,
    files: &mut Vec<(String, Vec<u8>)>,
    failures: &mut Vec<Value>,
    warnings: &mut Vec<Value>,
    children: &mut Vec<Child>,
) -> Result<()> {
    let boards: Vec<Id> = at
        .session()
        .project()
        .boards
        .iter()
        .filter(|(_, b)| {
            b.board
                .item
                .as_ref()
                .is_ok_and(|f| f.design.as_str() == part.as_str())
        })
        .filter_map(|(id, _)| Id::parse(id.as_str(), "part").ok())
        .collect();
    if formats.contains(&Format::Bom) {
        let ask = |format| super::bom::Ask {
            design: Some(part.as_str()),
            rev: None,
            format,
            build: false,
            by_block: false,
        };
        match super::bom::get(at.session(), &ask(Some("csv"))) {
            Ok(mut v) => {
                let csv = v["csv"].as_str().unwrap_or_default().to_owned();
                if let Some(o) = v.as_object_mut() {
                    o.remove("csv");
                }
                files.push(("bom/flat.csv".to_owned(), csv.into_bytes()));
                files.push((
                    "bom/bom.json".to_owned(),
                    crate::canonical::to_string(&v).into_bytes(),
                ));
            }
            Err(e) => failures.push(failure("bom/", &e)),
        }
    }
    if formats.contains(&Format::Assembly) {
        let gerber = ["gerber".to_owned()];
        let ask = crate::board::export::Ask {
            allow_errors: true,
            formats: &gerber,
            time_stamp: None,
            no_documents: false,
        };
        for b in &boards {
            match crate::board::export::package(at.session(), b.as_str(), &ask, &built.version) {
                Ok((v, blob)) => {
                    warnings.extend(export_warnings(b, &v));
                    let errors = v["drc"]["errors"].as_u64().unwrap_or(0);
                    if errors > 0 {
                        warnings.push(json!({"code": "package_board_drc", "board": b, "errors": errors,
                            "message": format!("board {b} has {errors} DRC error(s); its assembly files are packaged, its fabrication isn't this package's")}));
                    }
                    for (f, c) in crate::board::export::contents(&v, &blob) {
                        let function = f["function"].as_str().unwrap_or_default();
                        // ryueda 20.E: and the assembly drawings.
                        let assembly = function.starts_with("bom")
                            || function.starts_with("pick-and-place")
                            || (function == "drawing" && f["type"] == "assembly");
                        if assembly {
                            let name = f["name"].as_str().unwrap_or_default();
                            files.push((format!("assembly/{b}/{name}"), c.into_owned()));
                        }
                    }
                }
                Err(e) => failures.push(failure(&format!("assembly/{b}/"), &e)),
            }
        }
    }
    if formats.contains(&Format::Schematic) {
        let file = format!("schematic/{part}.pdf");
        match crate::output::output(
            at.session().project(),
            Some(part.as_str()),
            crate::output::Layers::default(),
            &Default::default(),
        ) {
            Ok((_, pdf)) => files.push((file, pdf)),
            Err(e) => failures.push(failure(&file, &e)),
        }
    }
    // The boards it assembles, each at the label it is released at in the
    // official commit (design 1035).
    let snap = at.session().snapshot();
    let releases = super::releases_or_none(session);
    for b in boards {
        let label =
            match ryupdm::state::derive_for::<crate::Eda>(&session.rooted(&snap), &b, &releases)
                .status
            {
                ryupdm::state::Status::Released(l) => Some(l),
                _ => None,
            };
        let package = if with_children && label.is_some() {
            Some(
                build(session, &b, label.as_deref(), None, built, false)?
                    .manifest
                    .hash(),
            )
        } else {
            None
        };
        children.push(Child {
            part: b,
            label,
            project: project.clone(),
            package,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::{design_in, library_in, manifest};

    #[test]
    fn a_commits_files_open_as_a_session_and_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("board");
        let git = |a: &[&str]| crate::git::tests::git(&root, a);
        manifest(&root, ProjectKind::Design, &[]);
        library_in(&root);
        design_in(&root);
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        let head = crate::git::revision(&root, "HEAD").unwrap().commit;
        // A working change the commit hasn't got.
        std::fs::write(root.join("style.json"), "{}").unwrap();
        let mut at = At::open(&root, &head).unwrap();
        let folder = at.folder().to_path_buf();
        assert!(folder.join(crate::project::MANIFEST).exists());
        assert!(
            !folder.join("style.json").exists(),
            "the commit's files only"
        );
        assert_eq!(
            at.session().project().manifest.project,
            crate::project::Project::load(&root)
                .unwrap()
                .manifest
                .project
        );
        drop(at);
        assert!(!folder.exists(), "gone with it");
    }

    /// #2746: a board's package holds neither its files nor its pictures
    /// where a file of it can't be read, and names the file for each.
    #[test]
    fn a_board_with_an_unreadable_file_makes_no_part_of_a_package() {
        let (dir, mut s) = crate::board::shapes::tests::session_with_via_in_pour();
        let root = dir.path().join("board");
        let part = Id::parse("b", "board").unwrap();
        let of = |s: &mut Session, formats: &[Format]| {
            let (mut files, mut failures, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
            let built = this_build();
            board_files(
                s,
                &part,
                formats,
                &built,
                &mut files,
                &mut failures,
                &mut warnings,
            );
            let names: Vec<String> = files.into_iter().map(|f| f.0).collect();
            (names, failures)
        };
        let (files, failures) = of(&mut s, &[Format::Render]);
        assert_eq!(files, ["render/top.png", "render/bottom.png"]);
        assert!(failures.is_empty(), "{failures:?}");
        let path = "boards/b/vias/v1.json";
        std::fs::write(root.join(path), "<<<<<<< HEAD\n").unwrap();
        let mut s = Session::open(&root).unwrap();
        let (files, failures) = of(&mut s, &[Format::Fab, Format::Render]);
        assert!(files.is_empty(), "{files:?}");
        let of: Vec<&Value> = failures.iter().map(|f| &f["file"]).collect();
        assert_eq!(of, ["fab/", "render/top.png", "render/bottom.png"]);
        for f in &failures {
            assert_eq!(f["code"], "invalid_json", "{f}");
            assert!(f["message"].as_str().unwrap().contains(path), "{f}");
        }
    }
}
