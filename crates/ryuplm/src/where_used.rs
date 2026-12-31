//! Where-used (design 734): every item whose own lines, or whose
//! representations' lines, name an item; in this catalogue, in other
//! catalogues' checkouts (`--in`, the `pdm.dependents` preference, the
//! work tree) and in their official releases.

use crate::error::Result;
use crate::id::{Id, ProjectId};
use crate::item::Item;
use crate::links::Key;
use crate::load::Catalogue;
use crate::reps::{At, Reps};
use crate::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The item asked about: its catalogue, ID and representations.
pub struct Target {
    pub catalogue: ProjectId,
    pub item: Id,
    pub links: Vec<Key>,
}

/// Item `id` of `cat` as a target.
pub fn target(cat: &Catalogue, id: &Id) -> Target {
    Target {
        catalogue: cat.manifest.project.clone(),
        item: id.clone(),
        links: cat.items[id]
            .links
            .iter()
            .map(|l| (l.product.clone(), l.project.clone(), l.part.clone()))
            .collect(),
    }
}

/// The rows of `items` (of the catalogue `own`) naming `t`: by an own
/// line (`{item, number, via: "own", line, quantity}`) or by a line of
/// one of their representations read at `at` (`{item, number, via:
/// <product>, key, quantity, rev}`). Representations are read only when
/// `t` has any; one that can't be read is a problem, not a failure, and
/// so is a file of one whose placements its lines are missing (#2550).
pub fn rows<'a>(
    own: &ProjectId,
    items: impl Iterator<Item = (&'a Id, &'a Item)>,
    t: &Target,
    reps: &mut dyn Reps,
    at: &At,
    problems: &mut Vec<Value>,
) -> Vec<Value> {
    rows_of(own, items, std::slice::from_ref(t), reps, at, problems)
        .pop()
        .unwrap_or_default()
}

/// [`rows`] for each of `ts` in one pass over `items`, each target's rows
/// in the order [`rows`] gives them: what `eco impact` asks of many
/// items at once. Representations are read once an item, when any
/// target has any.
pub fn rows_of<'a>(
    own: &ProjectId,
    items: impl Iterator<Item = (&'a Id, &'a Item)>,
    ts: &[Target],
    reps: &mut dyn Reps,
    at: &At,
    problems: &mut Vec<Value>,
) -> Vec<Vec<Value>> {
    let mut out: Vec<Vec<Value>> = ts.iter().map(|_| Vec::new()).collect();
    let mut by_item: std::collections::HashMap<(&ProjectId, &Id), Vec<usize>> =
        std::collections::HashMap::new();
    let mut by_link: std::collections::HashMap<(&str, &ProjectId, &Id), Vec<usize>> =
        std::collections::HashMap::new();
    for (k, t) in ts.iter().enumerate() {
        by_item.entry((&t.catalogue, &t.item)).or_default().push(k);
        for (pr, pj, pt) in &t.links {
            let v = by_link.entry((pr.as_str(), pj, pt)).or_default();
            if !v.contains(&k) {
                v.push(k);
            }
        }
    }
    for (id, item) in items {
        for l in &item.bom {
            let p = l.item.catalogue.as_ref().unwrap_or(own);
            for &k in by_item.get(&(p, &l.item.item)).into_iter().flatten() {
                out[k].push(json!({"item": id, "number": item.number, "via": "own",
                    "line": l.line, "quantity": l.quantity}));
            }
        }
        if by_link.is_empty() {
            continue;
        }
        for link in &item.links {
            match reps.lines(link, at) {
                Err(e) => problems.push(json!(e.with("item", id))),
                Ok(read) => {
                    problems.extend(
                        read.unread
                            .iter()
                            .map(|u| u.fault(id, link, &read.rev))
                            .filter(crate::bom::incomplete)
                            .map(|f| json!(f.error)),
                    );
                    for rl in &read.lines {
                        let Some(p) = rl.project.as_ref() else {
                            continue;
                        };
                        let key = (link.product.as_str(), p, &rl.part);
                        for &k in by_link.get(&key).into_iter().flatten() {
                            out[k].push(json!({"item": id, "number": item.number, "via": link.product,
                                "key": rl.key, "quantity": rl.quantity.to_string(), "rev": read.rev}));
                        }
                    }
                }
            }
        }
    }
    out
}

/// [`rows_of`] over every item of `cat`.
fn rows_in_of(
    cat: &Catalogue,
    ts: &[Target],
    reps: &mut dyn Reps,
    at: &At,
    problems: &mut Vec<Value>,
) -> Vec<Vec<Value>> {
    rows_of(
        &cat.manifest.project,
        cat.items.iter().map(|(i, x)| (i, &**x)),
        ts,
        reps,
        at,
        problems,
    )
}

/// [`rows`] over every item of `cat`.
pub fn rows_in(
    cat: &Catalogue,
    t: &Target,
    reps: &mut dyn Reps,
    at: &At,
    problems: &mut Vec<Value>,
) -> Vec<Value> {
    rows(
        &cat.manifest.project,
        cat.items.iter().map(|(i, x)| (i, &**x)),
        t,
        reps,
        at,
        problems,
    )
}

/// The rows of each official release of the items naming each of `ts`,
/// read at the commit that made it official: [`rows`] plus `{release,
/// state, commit}`, one list a target, from `history` (the release branch of the catalogue whose
/// working files are `files`). None outside a repository; a commit that
/// can't be read is a problem.
fn released_rows(
    history: Result<(ryu_git::Repo<crate::Plm>, ryupdm::history::Releases)>,
    files: &ryu_session::fresh::Files,
    ts: &[Target],
    reps: &mut dyn Reps,
    problems: &mut Vec<Value>,
    shown: &str,
) -> Vec<Vec<Value>> {
    let mut out: Vec<Vec<Value>> = ts.iter().map(|_| Vec::new()).collect();
    let Ok((repo, releases)) = history else {
        return out;
    };
    let config = ryupdm::config::Config::read_in(files, crate::catalogue::NAME).unwrap_or_default();
    let mut at_commit: BTreeMap<String, Option<Catalogue>> = BTreeMap::new();
    for (part, labels) in ryupdm::deps::parts::released(&releases, config.revisions) {
        for r in labels {
            if !at_commit.contains_key(&r.commit) {
                let read =
                    ryupdm::history::files_for::<crate::Plm>(repo.gix(), &r.commit, repo.prefix())
                        .and_then(|f| Catalogue::load(&f));
                let c = match read {
                    Ok(c) => Some(c),
                    Err(e) => {
                        problems.push(json!(e.with("folder", shown).with("commit", &r.commit)));
                        None
                    }
                };
                at_commit.insert(r.commit.clone(), c);
            }
            let Some(Some(cat)) = at_commit.get(&r.commit) else {
                continue;
            };
            let at = At::Commit(r.commit.clone());
            let found = rows_of(
                &cat.manifest.project,
                cat.items
                    .get_key_value(&part)
                    .into_iter()
                    .map(|(i, x)| (i, &**x)),
                ts,
                reps,
                &at,
                problems,
            );
            for (k, rows) in found.into_iter().enumerate() {
                for mut row in rows {
                    row["release"] = json!(r.label);
                    row["state"] = json!(r.state);
                    row["commit"] = json!(r.commit);
                    out[k].push(row);
                }
            }
        }
    }
    out
}

/// The folders where-used also searches: `within` when it names any
/// (relative ones from `root`), else the `pdm.dependents` preference
/// unless `skip`.
pub fn folders(root: &Path, within: &[String], skip: bool) -> Vec<PathBuf> {
    if !within.is_empty() {
        return within.iter().map(|f| root.join(f)).collect();
    }
    if skip {
        return Vec::new();
    }
    crate::check::elsewhere(&[])
}

/// How `bom.where_used` asks.
pub struct Ask<'a> {
    pub item: &'a str,
    pub within: &'a [String],
    pub no_dependents: bool,
    /// Working files only: no releases.
    pub working: bool,
}

/// One other checkout searched: its folder as shown, its project and rows
/// (working, released; `None` when it is this catalogue), or the error
/// opening it, and its problems.
type Searched = (
    String,
    std::result::Result<(Option<ProjectId>, Vec<Vec<Value>>, Vec<Vec<Value>>), Value>,
    Vec<Value>,
);

/// `f` of each of `dirs`, on up to eight threads each taking the next
/// folder as it finishes (so at most eight catalogues are held at once and
/// none waits for a wave, #1044), the results in `dirs`' order.
pub(crate) fn each_of<T: Send>(dirs: &[PathBuf], f: impl Fn(&Path) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found: Vec<(usize, T)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..dirs.len().min(8))
            .map(|_| {
                let (next, f) = (&next, &f);
                s.spawn(move || {
                    let mut done = Vec::new();
                    loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(dir) = dirs.get(k) else {
                            break;
                        };
                        done.push((k, f(dir)));
                    }
                    done
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("a where-used thread doesn't panic"))
            .collect()
    });
    let mut slots: Vec<Option<T>> = std::iter::repeat_with(|| None).take(dirs.len()).collect();
    for (k, r) in found {
        slots[k] = Some(r);
    }
    slots.into_iter().flatten().collect()
}

/// One other checkout searched: read once, its working rows and, unless
/// `working_only`, its official releases' rows.
fn search(
    dir: &Path,
    ts: &[Target],
    folders: &[PathBuf],
    working_only: bool,
    scans: &crate::reps::Scans,
) -> Searched {
    let shown = dir.display().to_string();
    let mut problems = Vec::new();
    let (files, c) = match crate::session::read_once(dir) {
        Ok(x) => x,
        Err(e) => {
            return (
                shown.clone(),
                Err(json!(e.with("folder", &shown))),
                problems,
            );
        }
    };
    if ts
        .first()
        .is_some_and(|t| c.manifest.project == t.catalogue)
    {
        return (shown, Ok((None, Vec::new(), Vec::new())), problems);
    }
    let mut r = crate::reps::Disk::new(
        crate::reps::Index::scan_with(&crate::reps::tops(dir, folders), scans),
        dir,
    );
    let w = rows_in_of(&c, ts, &mut r, &At::Working, &mut problems);
    let rel = if working_only {
        ts.iter().map(|_| Vec::new()).collect()
    } else {
        released_rows(
            crate::release::history_in(dir, &files),
            &files,
            ts,
            &mut r,
            &mut problems,
            &shown,
        )
    };
    (
        shown,
        Ok((Some(c.manifest.project.clone()), w, rel)),
        problems,
    )
}

/// `bom.where_used`: `{schema, item, number, catalogue, working,
/// released, problems, searched}`, rows from this catalogue then each
/// other catalogue found, each row with its `catalogue` and `folder`.
pub fn answer(session: &mut Session, ask: &Ask) -> Result<Value> {
    let id = session.catalogue().find(ask.item)?;
    let mut v = answers(session, &[id], ask.within, ask.no_dependents, ask.working)?;
    Ok(v.pop().expect("one answer an item"))
}

/// [`answer`] for each of `ids` (items of this catalogue), every
/// catalogue read and walked once for all of them: `eco impact`'s many
/// parts. Problems are the search's, shared by every answer.
pub fn answers(
    session: &mut Session,
    ids: &[Id],
    within: &[String],
    no_dependents: bool,
    working_only: bool,
) -> Result<Vec<Value>> {
    let tag = |rows: Vec<Value>, project: &ProjectId, folder: &str| -> Vec<Value> {
        rows.into_iter()
            .map(|mut r| {
                r["catalogue"] = json!(project);
                r["folder"] = json!(folder);
                r
            })
            .collect()
    };
    let history = (!working_only).then(|| crate::release::history(session));
    let snapshot = session.snapshot();
    let root = session.root().to_path_buf();
    let cat = session.catalogue();
    let ts: Vec<Target> = ids.iter().map(|id| target(cat, id)).collect();
    let folders = folders(&root, within, no_dependents);
    let mut problems = Vec::new();
    let here = root.display().to_string();
    // The folders' projects walked once, here, and shared with every other
    // checkout's scan below (#1044).
    let scans = crate::reps::Scans::default();
    let mut reps = crate::reps::Disk::new(
        crate::reps::Index::scan_with(&crate::reps::tops(&root, &folders), &scans),
        &root,
    );
    let project = cat.manifest.project.clone();
    let mut working: Vec<Vec<Value>> = rows_in_of(cat, &ts, &mut reps, &At::Working, &mut problems)
        .into_iter()
        .map(|r| tag(r, &project, &here))
        .collect();
    let mut released: Vec<Vec<Value>> = match history {
        Some(h) => released_rows(h, &snapshot, &ts, &mut reps, &mut problems, &here)
            .into_iter()
            .map(|r| tag(r, &project, &here))
            .collect(),
        None => ts.iter().map(|_| Vec::new()).collect(),
    };
    let others = crate::numbers::others(&root, &folders);
    let mut searched = Vec::new();
    // Other checkouts read once (no session, so no freshness stamps:
    // nothing here outlives the answer) and searched on up to eight
    // threads taking the next folder as they finish, so at most eight
    // catalogues are held at once and none waits for a wave (design 734's
    // bar: ten checkouts of 10,000 items in a second; #1044). The answer
    // keeps the folders' order.
    let results = each_of(&others, |dir| {
        search(dir, &ts, &folders, working_only, &scans)
    });
    for (shown, r, mut p) in results {
        problems.append(&mut p);
        match r {
            Err(e) => problems.push(e),
            Ok((None, _, _)) => {}
            Ok((Some(other), w, rel)) => {
                searched.push(shown.clone());
                for (k, rows) in w.into_iter().enumerate() {
                    working[k].extend(tag(rows, &other, &shown));
                }
                for (k, rows) in rel.into_iter().enumerate() {
                    released[k].extend(tag(rows, &other, &shown));
                }
            }
        }
    }
    Ok(ts
        .iter()
        .zip(working.into_iter().zip(released))
        .map(|(t, (w, r))| {
            json!({
                "schema": crate::bom::SCHEMA,
                "item": t.item,
                "number": cat.items[&t.item].number,
                "catalogue": t.catalogue,
                "working": w,
                "released": r,
                "problems": problems,
                "searched": searched,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bom::tests::{id, pcba};

    #[test]
    fn an_item_is_used_by_own_lines_and_by_representations() {
        let (f, mut reps) = pcba();
        let cat = Catalogue::load(&f).unwrap();
        let screw = target(&cat, &id("0000000000002"));
        let mut problems = Vec::new();
        let rows = rows_in(&cat, &screw, &mut reps, &At::Working, &mut problems);
        let got: Vec<(String, String, String)> = rows
            .iter()
            .map(|r| {
                (
                    r["item"].as_str().unwrap().to_owned(),
                    r["via"].as_str().unwrap().to_owned(),
                    r["quantity"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("0000000000001".into(), "own".into(), "4".into()),
                ("0000000000001".into(), "ryucad".into(), "4".into()),
            ]
        );
        assert_eq!(problems, Vec::<Value>::new());
        // The glue has no links: only own lines are searched.
        let glue = target(&cat, &id("0000000000004"));
        assert_eq!(
            rows_in(&cat, &glue, &mut reps, &At::Working, &mut problems).len(),
            1
        );
        // Another catalogue names this one's items by project and ID.
        let mut other = cat.clone();
        other.manifest.project = crate::id::ProjectId::from_bytes([8; 16]);
        for it in other.items.values_mut().map(std::sync::Arc::make_mut) {
            for l in &mut it.bom {
                l.item.catalogue = Some(cat.manifest.project.clone());
            }
        }
        let rows = rows_in(&other, &screw, &mut reps, &At::Working, &mut problems);
        assert_eq!(rows.iter().filter(|r| r["via"] == "own").count(), 1);
    }
}
