//! When ECOs arrived on the release branch (design 1027): the first-parent
//! chain walked once from the tip, each ECO's arrival the oldest commit of
//! the chain from which its file is as the tip has it. An ECO at the tip is
//! implemented; its arrival orders an item's history and tells whether it
//! came after a part's latest official record.

use crate::error::Result;
use crate::id::Id;
use crate::session::Session;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Where an implemented ECO arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    pub commit: String,
    /// Its place on the chain: 0 is the tip, larger is older.
    pub position: usize,
    /// The arrival commit's committer day, UTC (`YYYY-MM-DD`): what an
    /// item's History shows.
    pub date: String,
    /// Release and obsolete records that became official in that commit:
    /// `[{part, label, kind}]`.
    pub releases: Vec<Value>,
}

/// The release branch as ECOs read it.
#[derive(Clone, Debug, Default)]
pub struct History {
    /// The tip's commit, `None` with no release branch.
    pub tip: Option<String>,
    /// Each implemented ECO's arrival.
    pub arrived: BTreeMap<Id, Arrival>,
    /// Each implemented ECO's blob at the tip: what the commit guard and
    /// writes compare against.
    pub at_tip: BTreeMap<Id, gix::ObjectId>,
    /// Every commit of the chain's position.
    pub positions: HashMap<String, usize>,
}

/// The `changes` tree of `commit` below `prefix`, and its entries.
pub(crate) fn changes_of(
    repo: &gix::Repository,
    commit: gix::ObjectId,
    prefix: &str,
) -> Result<Option<(gix::ObjectId, BTreeMap<Id, gix::ObjectId>)>> {
    use ryupdm::history::git_error;
    let c = repo.find_commit(commit).map_err(git_error)?;
    let tree = c.tree().map_err(git_error)?;
    let path = format!("{prefix}{}", crate::ids::CHANGES);
    let Some(entry) = tree.lookup_entry_by_path(&path).map_err(git_error)? else {
        return Ok(None);
    };
    let id = entry.object_id();
    let sub = repo.find_tree(id).map_err(git_error)?;
    let mut out = BTreeMap::new();
    for e in sub.iter() {
        let e = e.map_err(git_error)?;
        let name = e.filename().to_string();
        if let Some(eco) = crate::ids::eco_of(&format!("{}/{name}", crate::ids::CHANGES)) {
            out.insert(eco, e.oid().to_owned());
        }
    }
    Ok(Some((id, out)))
}

/// Walks the release branch's first-parent chain (Decision 9).
pub fn read(
    repo: &ryu_git::Repo<crate::Plm>,
    branch: &str,
    releases: &ryupdm::history::Releases,
) -> Result<History> {
    use ryupdm::history::git_error;
    let g = repo.gix();
    let prefix = repo.prefix();
    let Some(b) = ryupdm::history::branch(g, branch)? else {
        return Ok(History::default());
    };
    let tip = gix::ObjectId::from_hex(b.tip.as_bytes()).map_err(git_error)?;
    let mut h = History {
        tip: Some(b.tip.clone()),
        ..History::default()
    };
    let Some((mut tree, at_tip)) = changes_of(g, tip, prefix)? else {
        // No ECO at the tip: nothing arrived, so nothing can cover a
        // proposal and no position is asked; the chain isn't walked.
        return Ok(h);
    };
    h.at_tip = at_tip.clone();
    let mut live = at_tip;
    let mut newer = (tip, 0usize);
    let mut next = g
        .find_commit(tip)
        .map_err(git_error)?
        .parent_ids()
        .next()
        .map(|p| p.detach());
    h.positions.insert(tip.to_string(), 0);
    let mut i = 1;
    let settle = |h: &mut History, eco: Id, at: (gix::ObjectId, usize)| {
        h.arrived.insert(
            eco,
            Arrival {
                commit: at.0.to_string(),
                position: at.1,
                date: String::new(),
                releases: Vec::new(),
            },
        );
    };
    while let Some(id) = next {
        h.positions.insert(id.to_string(), i);
        if !live.is_empty() {
            match changes_of(g, id, prefix)? {
                Some((t, _)) if t == tree => {}
                Some((t, entries)) => {
                    tree = t;
                    let gone: Vec<Id> = live
                        .iter()
                        .filter(|(e, blob)| entries.get(*e) != Some(*blob))
                        .map(|(e, _)| e.clone())
                        .collect();
                    for e in gone {
                        live.remove(&e);
                        settle(&mut h, e, newer);
                    }
                }
                None => {
                    for e in std::mem::take(&mut live).into_keys() {
                        settle(&mut h, e, newer);
                    }
                }
            }
        }
        newer = (id, i);
        i += 1;
        next = g
            .find_commit(id)
            .map_err(git_error)?
            .parent_ids()
            .next()
            .map(|p| p.detach());
    }
    // What the oldest commit (a root, or a shallow clone's end) still holds
    // arrived there.
    for e in std::mem::take(&mut live).into_keys() {
        settle(&mut h, e, newer);
    }
    // Releases official at each arrival.
    let mut by_commit: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (path, o) in &releases.official {
        if let Some((part, label, kind)) = ryupdm::history::record_at(path) {
            by_commit
                .entry(o.commit.as_str())
                .or_default()
                .push(json!({"part": part, "label": label, "kind": kind.as_str()}));
        }
    }
    for a in h.arrived.values_mut() {
        a.releases = by_commit
            .get(a.commit.as_str())
            .cloned()
            .unwrap_or_default();
    }
    // Each arrival's day, one commit read per arrival commit.
    let mut days: BTreeMap<String, String> = BTreeMap::new();
    for a in h.arrived.values_mut() {
        if let Some(d) = days.get(&a.commit) {
            a.date = d.clone();
            continue;
        }
        let oid = gix::ObjectId::from_hex(a.commit.as_bytes()).map_err(git_error)?;
        let secs = g
            .find_commit(oid)
            .map_err(git_error)?
            .time()
            .map_err(git_error)?
            .seconds;
        let d = crate::day::Day::from_unix_days(secs.div_euclid(86_400))
            .as_str()
            .to_owned();
        days.insert(a.commit.clone(), d.clone());
        a.date = d;
    }
    Ok(h)
}

/// The session's history, cached by the release branch's tip.
pub fn history(session: &mut Session) -> Result<Arc<History>> {
    let (repo, releases) = match crate::release::history(session) {
        Ok(x) => x,
        Err(_) => return Ok(Arc::new(History::default())),
    };
    let config = ryupdm::config::Config::read_in(&session.snapshot(), crate::catalogue::NAME)?;
    let key = format!(
        "{}@{}",
        repo.prefix(),
        releases
            .branch
            .as_ref()
            .map(|b| b.tip.as_str())
            .unwrap_or("")
    );
    if let Some((k, h)) = &session.eco_history
        && *k == key
    {
        return Ok(h.clone());
    }
    let h = Arc::new(read(&repo, &config.release_branch, &releases)?);
    session.eco_history = Some((key, h.clone()));
    Ok(h)
}

/// Where ECO `id` arrived, when it is implemented.
pub fn arrival(session: &mut Session, id: &Id) -> Option<Arrival> {
    history(session).ok()?.arrived.get(id).cloned()
}

/// The implemented ECO listing `part` that arrived after its latest
/// official record, newest first: what covers a later release proposal.
pub fn earlier(
    h: &History,
    releases: &ryupdm::history::Releases,
    cat: &crate::load::Catalogue,
    part: &Id,
) -> Option<Id> {
    let latest = releases
        .official
        .iter()
        .filter(|(p, _)| ryupdm::history::record_at(p).is_some_and(|(id, _, _)| id == *part))
        .filter_map(|(_, o)| h.positions.get(&o.commit).copied())
        .min()?; // the smallest position is the newest commit
    h.arrived
        .iter()
        .filter(|(id, a)| {
            a.position < latest
                && cat
                    .ecos
                    .get(*id)
                    .is_some_and(|e| e.lists(part) && e.resolution.is_none())
        })
        .min_by_key(|(_, a)| a.position)
        .map(|(id, _)| id.clone())
}

/// `eco_implemented_changed` when ECO `id` is implemented (at the release
/// branch's tip): implemented ECOs don't change.
pub fn refuse_implemented(session: &mut Session, id: &Id) -> Result<()> {
    let h = history(session)?;
    if h.at_tip.contains_key(id) {
        return Err(crate::error::Error::new(
            crate::error::Code::EcoImplementedChanged,
            format!("ECO {id} is implemented (on the release branch): it doesn't change; a later ECO supersedes it"),
        )
        .with("eco", id)
        .with("tip", h.tip.clone().unwrap_or_default()));
    }
    Ok(())
}

/// The commit guard's ECO half: for each catalogue the index holds, every
/// staged ECO file the release branch's tip holds with other bytes, and
/// every one the index no longer has. As `ryupdm::release::guard_for`.
pub fn guard(
    here: &std::path::Path,
) -> Result<Vec<(std::path::PathBuf, Vec<crate::error::Error>)>> {
    let Some(repo) = ryu_git::discover_upwards(here, false) else {
        return Ok(Vec::new());
    };
    let Some(workdir) = repo.workdir().map(std::path::Path::to_path_buf) else {
        return Ok(Vec::new());
    };
    let Ok(index) = repo.open_index() else {
        return Ok(Vec::new());
    };
    let mut staged: BTreeMap<String, gix::ObjectId> = BTreeMap::new();
    let mut prefixes = std::collections::BTreeSet::new();
    for e in index.entries() {
        if e.stage() != gix::index::entry::Stage::Unconflicted {
            continue;
        }
        let path = e.path(&index).to_string();
        if path == crate::catalogue::MANIFEST {
            prefixes.insert(String::new());
        } else if let Some(dir) = path.strip_suffix(&format!("/{}", crate::catalogue::MANIFEST)) {
            prefixes.insert(format!("{dir}/"));
        }
        staged.insert(path, e.id);
    }
    // A branch that forked before an ECO merged doesn't hold it: only the
    // ECOs HEAD's tree holds are judged.
    let head = repo.head_id().ok().map(|i| i.detach().to_string());
    let mut out = Vec::new();
    for prefix in prefixes {
        let root = prefix
            .split('/')
            .filter(|s| !s.is_empty())
            .fold(workdir.clone(), |p, s| p.join(s));
        // No session and no catalogue (this runs on every commit): the
        // release branch named by the staged settings, else HEAD's, and
        // its tip's ECO files; a tip without `changes/` is skipped.
        let settings = format!("{prefix}{}", ryupdm::PDM_CONFIG);
        let bytes = match staged.get(&settings) {
            Some(b) => Some(
                repo.find_object(*b)
                    .map_err(ryupdm::history::git_error)?
                    .data
                    .clone(),
            ),
            None => match &head {
                Some(c) => ryupdm::history::file_at(&repo, c, &prefix, ryupdm::PDM_CONFIG)?,
                None => None,
            },
        };
        let config = bytes
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| crate::canonical::parse(&t).ok())
            .and_then(|v| ryupdm::config::Config::from_json_in(&v, crate::catalogue::NAME).ok())
            .unwrap_or_default();
        let Some(branch) = ryupdm::history::branch(&repo, &config.release_branch)? else {
            continue;
        };
        let tip =
            gix::ObjectId::from_hex(branch.tip.as_bytes()).map_err(ryupdm::history::git_error)?;
        let Some((_, at_tip)) = changes_of(&repo, tip, &prefix)? else {
            continue;
        };
        let mut found = Vec::new();
        for (id, blob) in &at_tip {
            let rel = crate::ids::eco_path(id);
            let held = match &head {
                Some(c) => ryupdm::history::file_at(&repo, c, &prefix, &rel)?.is_some(),
                None => false,
            };
            if !held {
                continue;
            }
            let path = format!("{prefix}{rel}");
            match staged.get(&path) {
                Some(b) if b == blob => {}
                other => found.push(
                    crate::error::Error::new(
                        crate::error::Code::EcoImplementedChanged,
                        format!(
                            "ECO {id} is implemented: this commit would {} it",
                            if other.is_none() { "delete" } else { "change" }
                        ),
                    )
                    .with("eco", id)
                    .with("path", &path)
                    .with("deleted", other.is_none()),
                ),
            }
        }
        if !found.is_empty() {
            out.push((root, found));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn an_eco_arrives_with_the_merge_that_brings_it() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        crate::server::init(&root, None).unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "catalogue"]);
        git(&root, &["checkout", "-q", "-b", "change"]);
        let mut s = Session::open(&root).unwrap();
        let id = crate::ecos::create(
            &mut s,
            crate::ecos::New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        // It lists an item, so the item's history names it.
        crate::items::create(&mut s, Default::default(), Some("A-1".into()), None, None).unwrap();
        crate::ecos::affect(
            &mut s,
            &id,
            &["A-1".into()],
            &crate::ecos::Dispositions {
                stock: Some("use_as_is".into()),
                wip: Some("rework".into()),
                field: Some("use_as_is".into()),
                effectivity: Some("immediate".into()),
                notes: None,
            },
            None,
        )
        .unwrap();
        let id = Id::parse(&id, "eco").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "an ECO"]);
        assert!(arrival(&mut s, &id).is_none(), "open on its branch");
        git(&root, &["checkout", "-q", "main"]);
        git(&root, &["merge", "-q", "--no-ff", "change", "-m", "merge"]);
        let mut s = Session::open(&root).unwrap();
        let a = arrival(&mut s, &id).expect("implemented");
        let tip = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert_eq!(
            a.commit,
            tip.trim(),
            "the merge commit, on main's first-parent chain"
        );
        assert_eq!(a.position, 0);
        // Its day is its arrival commit's committer day, UTC.
        let secs: i64 = String::from_utf8(
            std::process::Command::new("git")
                .current_dir(&root)
                .args(["show", "-s", "--format=%ct", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .parse()
        .unwrap();
        assert_eq!(
            a.date,
            crate::day::Day::from_unix_days(secs.div_euclid(86_400)).as_str()
        );
        let h = crate::items::history(&mut s, "A-1").unwrap();
        assert_eq!(h["implemented"][0]["date"], a.date.as_str());
        // Later commits don't move it.
        std::fs::write(root.join("x.txt"), "x").unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "later"]);
        let mut s = Session::open(&root).unwrap();
        let b = arrival(&mut s, &id).unwrap();
        assert_eq!(b.commit, a.commit);
        assert_eq!(b.position, 1);
        // Editing it is refused, through ryuplm …
        let e = crate::ecos::edit(
            &mut s,
            id.as_str(),
            crate::ecos::New {
                title: Some("Changed".into()),
                ..Default::default()
            },
            vec![],
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::EcoImplementedChanged);
        assert_eq!(
            crate::ecos::remove(&mut s, id.as_str(), None)
                .unwrap_err()
                .code,
            crate::error::Code::EcoImplementedChanged
        );
        // … by check, when edited by hand …
        let path = root.join(crate::ids::eco_path(&id));
        let mut text = std::fs::read_to_string(&path).unwrap();
        let was = text.clone();
        text = text.replace("\"title\": \"T\"", "\"title\": \"Edited\"");
        assert_ne!(text, was, "the edit took");
        std::fs::write(&path, &text).unwrap();
        let mut s = Session::open(&root).unwrap();
        let r = crate::check::report(&mut s, &[], None, &crate::day::today()).unwrap();
        assert!(
            r["faults"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "eco_implemented_changed"),
            "{r}"
        );
        // … and by the commit guard, staged.
        git(&root, &["add", "-A"]);
        let found = guard(&root).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].1[0].code,
            crate::error::Code::EcoImplementedChanged
        );
    }

    #[test]
    fn an_eco_after_the_latest_release_covers_its_proposal() {
        let part = Id::parse("0000000000001", "item").unwrap();
        let eco = Id::parse("e000000000001", "eco").unwrap();
        let mut h = History::default();
        h.positions.insert("r".repeat(40), 3);
        h.arrived.insert(
            eco.clone(),
            Arrival {
                commit: "e".repeat(40),
                position: 1,
                date: String::new(),
                releases: vec![],
            },
        );
        let mut releases = ryupdm::history::Releases::default();
        releases.official.insert(
            "releases/0000000000001/A.json".into(),
            ryupdm::history::Official {
                commit: "r".repeat(40),
                blob: gix::ObjectId::null(gix::hash::Kind::Sha1),
                shallow: false,
            },
        );
        let mut f = crate::load::tests::files(&[("0000000000001", "A-1")]);
        let mut e = crate::eco::Eco::new("ECO-1", "T");
        e.put_item(&part, None, None);
        f.insert(crate::ids::eco_path(&eco), e.to_text().into_bytes());
        let cat = crate::load::Catalogue::load(&f).unwrap();
        assert_eq!(earlier(&h, &releases, &cat, &part), Some(eco.clone()));
        // Arrived with the release, or before it: not after.
        h.arrived.get_mut(&eco).unwrap().position = 3;
        assert_eq!(earlier(&h, &releases, &cat, &part), None);
    }

    /// The commit guard on a catalogue whose release branch holds no ECO:
    /// nothing found and no catalogue loaded (it runs on every commit).
    #[test]
    fn the_guard_without_ecos_loads_nothing() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        crate::server::init(&root, None).unwrap();
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-q", "-m", "catalogue"]);
        let mut s = Session::open(&root).unwrap();
        crate::items::create(&mut s, Default::default(), Some("A-1".into()), None, None).unwrap();
        git(&root, &["add", "-A"]);
        let before = crate::load::loads();
        assert!(guard(&root).unwrap().is_empty());
        assert_eq!(crate::load::loads(), before, "the guard loaded a catalogue");
    }
}
