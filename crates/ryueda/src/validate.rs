//! Merge validation (design 518): what a merge in progress leaves to
//! settle in a ryueda project, and settling it. `merge.status` lists the
//! conflicts in the files' records, the paths Git left unmerged (a file
//! deleted on one side and changed on the other, one merged as lines, a
//! model file), and each block whose layout the merge leaves to merge
//! (Task 13). Each item has a stable ID, its files, what it concerns as
//! reference paths, the side that caused it, its choices and its planned
//! repairs. ryueda never touches the index: once a file is settled, `git
//! add` and the commit are the agent's or the person's.

use crate::error::{Code, Error, Result};
use crate::git::Repo;
use crate::id::Id;
use crate::project::Project;
use crate::session::Session;
use ryu_git::value::{Conflict, Kind};
use ryu_git::{MergeState, Unmerged};
use ryu_session::fresh::Files;
use ryusch::layout::Layout;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

/// Every kind `merge.status` reports. The strings are stable.
pub const KINDS: [&str; 20] = [
    "value",
    "delete_edit",
    "order",
    "id_collision",
    "modify_delete",
    "merge_unparsed",
    "layout_pending",
    "layout_conflict",
    "layout_stale",
    "refdes_clash",
    "annotate_conflict",
    "name_clash",
    "merge_faults",
    "pdm_broke",
    "board_clash",
    "board_unchecked",
    "layout_whole",
    "board_redundant",
    "component_redundant",
    "same_part",
];

/// What the merge broke in PDM (`ryupdm::merge::validate_for`): each
/// fault the merged files have that neither side had, blamed on the side
/// whose change completes it. A stale or out-of-sequence proposal has the
/// repair `withdraw`, which deletes its record; a property fault is
/// settled by `props set`.
fn pdm_broke(root: &Path, repo: &Repo, state: &MergeState, working: &Files) -> Result<Vec<Value>> {
    let working = own(working);
    // Without settings or records there is nothing PDM could break.
    if !working.keys().any(|p| crate::pdm::pdm_file(p)) {
        return Ok(Vec::new());
    }
    let s = sides(root, state)?;
    let config = ryupdm::config::Config::read_in(&working, crate::pdm::NAME).unwrap_or_default();
    let releases =
        ryupdm::history::Releases::read(repo.gix(), repo.prefix(), &config).unwrap_or_default();
    Ok(
        ryupdm::merge::validate_for::<crate::Eda>(&s.base, &s.ours, &s.theirs, &working, &releases)
            .into_iter()
            .map(|b| {
                let plan = b.plan();
                let mut c = item(
                    plan.id.clone(),
                    "pdm_broke",
                    b.files.clone(),
                    plan.concerns,
                    b.cause.as_str(),
                    plan.message,
                );
                c["error"] = json!({"code": b.code, "message": b.message, "details": b.details});
                if let Some(summary) = plan.withdraw {
                    c["repairs"] =
                        json!([{"id": "withdraw", "summary": summary, "files": [b.path]}]);
                }
                c
            })
            .collect(),
    )
}

/// The error for a request that needs a merge when there is none.
pub fn not_merging(root: &Path) -> Error {
    Error::new(
        Code::NotMerging,
        format!(
            "Git is in no merge, cherry-pick, revert or rebase step at {}",
            root.display()
        ),
    )
    .with("path", root)
}

/// The repository and the merge it is in, or why there is none.
fn merging(root: &Path) -> Result<(Repo, MergeState)> {
    let repo: Repo = ryu_git::repo::repo(root)?;
    let state = repo.merge_state()?.ok_or_else(|| not_merging(root))?;
    Ok((repo, state))
}

/// The project's own files: never an alias's (`../…`), which this
/// project's merge doesn't hold.
pub fn own(files: &Files) -> Files {
    files
        .iter()
        .filter(|(p, _)| !p.starts_with("../"))
        .map(|(p, b)| (p.clone(), b.clone()))
        .collect()
}

/// What a file, and a pointer in it, are about, as stage 3's reference
/// paths: a block's component (a pin of it), net, instance, port or bus;
/// a board's object (`<board>:track/<id>`), a placement by its occurrence
/// until [`label_parts`] gives it its designator (#2159).
pub fn concerns(path: &str, pointer: &str) -> Value {
    let seg: Vec<&str> = path.trim_end_matches(".json").split('/').collect();
    let ptr: Vec<String> = pointer
        .split('/')
        .skip(1)
        .map(ryu_git::value::unescape)
        .collect();
    let first = |name: &str| match ptr.as_slice() {
        [s, id, ..] if s == name => Some(id.clone()),
        _ => None,
    };
    let mut refs = Vec::new();
    let block = match seg.as_slice() {
        ["blocks", b, "components", c] => {
            refs.push(match first("pins") {
                Some(pin) => format!("{b}/{c}/{pin}"),
                None => format!("{b}/{c}"),
            });
            Some(*b)
        }
        ["blocks", b, "nets", n] => {
            refs.push(format!("{b}/{n}"));
            Some(*b)
        }
        ["blocks", b, "instances", i] => {
            refs.push(format!("{b}/instance:{i}"));
            Some(*b)
        }
        ["blocks", b, "block"] => {
            if let Some(p) = first("ports") {
                refs.push(format!("{b}/port:{p}"));
            } else if let Some(x) = first("buses") {
                refs.push(format!("{b}/bus:{x}"));
            }
            Some(*b)
        }
        ["blocks", b, ..] => Some(*b),
        _ => None,
    };
    let board = match seg.as_slice() {
        ["boards", b, folder, stem] => {
            if let Some(r) = crate::board::diff::object_ref(b, folder, stem) {
                refs.push(r);
            }
            Some(*b)
        }
        ["boards", b, ..] => Some(*b),
        _ => None,
    };
    let mut v = json!({ "refs": refs });
    if let Some(b) = block {
        v["block"] = json!(b);
    }
    if let Some(b) = board {
        v["board"] = json!(b);
    }
    v
}

/// Names each board item's parts by designator, as the board's other
/// references do (`main:R1`, not `main:r1`), where the merged project
/// flattens its design; else the occurrence stays (#2159).
fn label_parts(conflicts: &mut [Value], p: &Project) {
    let mut names: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for c in conflicts {
        let Some(board) = c["concerns"]["board"].as_str().map(str::to_owned) else {
            continue;
        };
        let Ok(id) = Id::parse(&board, "board") else {
            continue;
        };
        let labels = names
            .entry(board.clone())
            .or_insert_with(|| crate::board::clash::part_labels(p, &id));
        for r in c["concerns"]["refs"].as_array_mut().into_iter().flatten() {
            let label = r
                .as_str()
                .and_then(|r| r.split_once(':'))
                .and_then(|(_, occ)| labels.get(occ));
            if let Some(l) = label {
                *r = json!(format!("{board}:{l}"));
            }
        }
    }
}

/// What `--expect` guards for a conflict ID: its board (`board:<b>…`,
/// `faults:board:<b>…` and files under `boards/<b>/`, as `board:<b>`;
/// plan 14.C), its block (`blocks/<b>/…`, `<b>#…`, `name:<b>/…`), else
/// the project (`refdes:…`, `name:/…`, `faults:erc:…`, and every other
/// file).
pub fn scope(conflict: &str) -> String {
    let board_of = |rest: &str| {
        format!(
            "board:{}",
            rest.split(['/', '#']).next().unwrap_or_default()
        )
    };
    if let Some(rest) = conflict
        .strip_prefix("board:")
        .or_else(|| conflict.strip_prefix("faults:board:"))
        .or_else(|| conflict.strip_prefix("redundant:"))
    {
        return board_of(rest);
    }
    if let Some(rest) = conflict.strip_prefix("name:") {
        let block = rest.split('/').next().unwrap_or_default();
        return if block.is_empty() {
            "project".to_owned()
        } else {
            block.to_owned()
        };
    }
    // A duplicate component's item is its block's (ryueda 22.A).
    if let Some(rest) = conflict.strip_prefix("duplicate:") {
        return rest.split('/').next().unwrap_or_default().to_owned();
    }
    if conflict.starts_with("refdes:") || conflict.starts_with("faults:erc:") {
        return "project".to_owned();
    }
    let conflict = conflict.strip_prefix("faults:").unwrap_or(conflict);
    if let Some(rest) = conflict.strip_prefix("boards/") {
        return board_of(rest);
    }
    let path = conflict.split('#').next().unwrap_or_default();
    match path.strip_prefix("blocks/") {
        Some(rest) => rest.split('/').next().unwrap_or_default().to_owned(),
        // `<block>#area:<n>`, `<block>#layout`: a block ID has no `/` or `.`.
        None if !path.is_empty() && !path.contains(['/', '.']) => path.to_owned(),
        None => "project".to_owned(),
    }
}

/// The message for a conflict in a file's record.
fn record_message(path: &str, pointer: &str, c: &Conflict) -> String {
    let at = if pointer.is_empty() {
        path.to_owned()
    } else {
        format!("{path} at {pointer}")
    };
    match c.kind {
        Kind::Value => format!("{at}: changed differently on each side"),
        Kind::DeleteEdit => format!("{at}: removed on one side, and changed or used on the other"),
        Kind::Order => format!("{at}: each side puts this somewhere else in its list"),
        Kind::IdCollision => format!("{at}: each side added something different under this ID"),
        Kind::LayoutPending => format!("{at}: a layout both sides changed"),
    }
}

/// An item as `merge.status` reports it.
pub(crate) fn item(
    id: String,
    kind: &str,
    files: Vec<String>,
    concerns: Value,
    cause: &str,
    message: String,
) -> Value {
    json!({
        "id": id, "kind": kind, "files": files, "concerns": concerns, "cause": cause,
        "message": message, "choices": [], "repairs": [],
    })
}

/// A file's JSON, if it is JSON.
pub(crate) fn json_of(bytes: &[u8]) -> Option<Value> {
    crate::canonical::parse(std::str::from_utf8(bytes).ok()?).ok()
}

/// A side's version of a file, as an item shows it: its JSON, or its text
/// when it isn't JSON; `None` when the side has no file.
fn shown(bytes: Option<&[u8]>) -> Option<Value> {
    let b = bytes?;
    Some(json_of(b).unwrap_or_else(|| Value::String(String::from_utf8_lossy(b).into_owned())))
}

/// What an `id_collision`'s sides differ in (#1361): each leaf by JSON
/// pointer, theirs against ours, objects walked by key and arrays as one
/// value, as `diff` walks them ([`crate::diff::changes`]); a side that
/// lacks a leaf has no value for it.
pub(crate) fn differs(ours: Option<&Value>, theirs: Option<&Value>) -> Vec<Value> {
    let mut c = Vec::new();
    crate::diff::changes("", ours, theirs, &mut c);
    c.into_iter()
        .map(|x| {
            let mut d = json!({ "at": x["at"] });
            if let Some(o) = x.get("from") {
                d["ours"] = o.clone();
            }
            if let Some(t) = x.get("to") {
                d["theirs"] = t.clone();
            }
            d
        })
        .collect()
}

/// The conflicts in the working files' records, but for a layout's
/// pending entry (Task 13 lists those by block).
fn records(working: &Files, sides: Option<&Sides>) -> Vec<Value> {
    let mut out = Vec::new();
    for (path, bytes) in working {
        let Some(v) = json_of(bytes) else { continue };
        for (pointer, c) in ryu_git::value::record(&v) {
            if c.kind == Kind::LayoutPending {
                continue;
            }
            let mut x = item(
                format!("{path}#{pointer}"),
                c.kind.as_str(),
                vec![path.clone()],
                concerns(path, &pointer),
                "both",
                record_message(path, &pointer, &c),
            );
            x["pointer"] = json!(pointer);
            for (k, side) in [("base", &c.base), ("ours", &c.ours), ("theirs", &c.theirs)] {
                if let Some(s) = side {
                    x[k] = s.clone();
                }
            }
            if c.kind == Kind::IdCollision {
                let d = differs(c.ours.as_ref(), c.theirs.as_ref());
                if !d.is_empty() {
                    let first: Vec<&str> =
                        d.iter().take(3).filter_map(|x| x["at"].as_str()).collect();
                    let more = if d.len() > 3 { ", …" } else { "" };
                    let at = if pointer.is_empty() {
                        path.clone()
                    } else {
                        format!("{path} at {pointer}")
                    };
                    x["message"] = json!(format!(
                        "{at}: each side added something different under this ID ({}{more})",
                        first.join(", ")
                    ));
                }
                x["differs"] = json!(d);
            }
            x["choices"] = json!(["ours", "theirs", "value"]);
            // A library object both sides made under one readable ID:
            // theirs' can take the next one.
            if c.kind == Kind::IdCollision
                && pointer.is_empty()
                && let Some((folder, id)) = crate::clash::library_object(path)
            {
                let to = crate::name::free(id, |s| {
                    working.contains_key(&format!("library/{folder}/{s}.json"))
                });
                let mut repairs = vec![
                    json!({"id": "renumber", "to": to.as_str(), "summary": format!(
                        "theirs' {id} becomes {to}, and what the merge took from theirs that names {id} names {to}"
                    )}),
                ];
                // ryueda 23.F (#1616): one part both ways, one side's file
                // the other's plus additions: keep the fuller, first.
                if folder == "components"
                    && let (Some(o), Some(t)) = (&c.ours, &c.theirs)
                    && let Some(f) = crate::libcomp::fuller(o, t)
                {
                    repairs.insert(0, same_part_repair(id, f, &x["differs"]));
                }
                x["repairs"] = json!(repairs);
            }
            out.push(x);
        }
    }
    keep_both_offers(&mut out, working, sides);
    out
}

/// The `same_part` repair of a library component's collision (ryueda
/// 23.F, #1616): keep `f`'s side, whose file is the other's plus what
/// `differs` lists (ours on a tie).
fn same_part_repair(id: &str, f: crate::libcomp::Fuller, differs: &Value) -> Value {
    use crate::libcomp::Fuller;
    let keep = match f {
        Fuller::Theirs => "theirs",
        Fuller::Ours | Fuller::Same => "ours",
    };
    let adds: Vec<&str> = differs
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d.get(keep).is_some())
        .filter_map(|d| d["at"].as_str())
        .collect();
    let summary = if adds.is_empty() {
        format!("the same part both ways: keep {keep}' {id}")
    } else {
        format!(
            "the same part both ways: keep {keep}' {id}, which adds {}",
            adds.join(", ")
        )
    };
    json!({"id": "same_part", "keep": keep, "summary": summary})
}

/// The ID theirs' object takes under `keep_both`: the first free one
/// among every ID of its kind in the merged files and both sides (a
/// block's components, nets and instances share one).
fn free_for(what: &crate::clash::Collided, working: &Files, sides: &Sides) -> Option<String> {
    use crate::clash::Collided;
    let (dirs, id): (Vec<String>, &String) = match what {
        Collided::Component { block, id } | Collided::Net { block, id } => (
            ["components", "nets", "instances"]
                .iter()
                .map(|d| format!("blocks/{block}/{d}/"))
                .collect(),
            id,
        ),
        Collided::Rail { id } => (vec!["rails/".to_owned()], id),
        Collided::Placement { .. } => return None,
    };
    let taken = |s: &str| {
        [working, &sides.ours, &sides.theirs]
            .iter()
            .any(|f| dirs.iter().any(|d| f.contains_key(&format!("{d}{s}.json"))))
    };
    Some(crate::name::free(id, taken).to_string())
}

/// `keep_both` (#860) on each whole-file collision of a component, a net
/// or a rail, and on each placement collision of a component that has
/// one, the partners listed under `with` (settled together).
fn keep_both_offers(out: &mut [Value], working: &Files, sides: Option<&Sides>) {
    use crate::clash::{Collided, collided, occurrence_blocks};
    let Some(sides) = sides else { return };
    let whole: Vec<(usize, Collided)> = out
        .iter()
        .enumerate()
        .filter(|(_, x)| x["kind"] == "id_collision" && x["pointer"] == "")
        .filter_map(|(i, x)| Some((i, collided(x["files"][0].as_str()?)?)))
        .collect();
    for (i, what) in &whole {
        let Some(to) = free_for(what, working, sides) else {
            continue;
        };
        let mut with = vec![out[*i]["id"].clone()];
        let mut partners = Vec::new();
        if let Collided::Component { block, id: c } = what {
            for (j, p) in &whole {
                if let Collided::Placement { occurrence, .. } = p {
                    let last = occurrence.rsplit('/').next().unwrap_or_default();
                    if last == c && occurrence_blocks(working, occurrence).contains(block) {
                        with.push(out[*j]["id"].clone());
                        partners.push((*j, occurrence.clone()));
                    }
                }
            }
        }
        let summary = |what: &str| {
            format!(
                "keep ours' {what} as it is and write theirs' under {to}: what the merge took from theirs that names it follows"
            )
        };
        out[*i]["repairs"] = json!([{"id": "keep_both", "to": to, "summary": summary("object")}]);
        if with.len() > 1 {
            with.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
            out[*i]["with"] = json!(with);
            for (j, occ) in partners {
                let new_occ = match occ.rsplit_once('/') {
                    Some((head, _)) => format!("{head}/{to}"),
                    None => to.clone(),
                };
                out[j]["repairs"] = json!([{"id": "keep_both", "to": to, "occurrence": new_occ,
                    "summary": summary("placement")}]);
                out[j]["with"] = json!(with);
                if let Some(Collided::Placement { board, .. }) =
                    out[j]["files"][0].as_str().and_then(collided)
                {
                    out[j]["concerns"]["board"] = json!(board);
                }
            }
        }
    }
}

/// What Git left unmerged that the records don't say: files deleted on
/// one side and changed on the other, files it merged as lines, model
/// files (binary to Git). Those now settled in the working files wait for
/// `git add` (`unstaged`).
fn unmerged(working: &Files, paths: &BTreeMap<String, Unmerged>) -> (Vec<Value>, Vec<String>) {
    let (mut conflicts, mut unstaged) = (Vec::new(), Vec::new());
    for (path, u) in paths {
        let file = working.get(path).map(|b| b.to_vec());
        let what = concerns(path, "");
        let mut x = if u.ours.is_none() || u.theirs.is_none() {
            // Deleted in the working files: settled, waiting for `git rm`.
            if file.is_none() {
                unstaged.push(path.clone());
                continue;
            }
            let by = if u.ours.is_none() { "ours" } else { "theirs" };
            let mut x = item(
                format!("{path}#"),
                "modify_delete",
                vec![path.clone()],
                what,
                "both",
                format!(
                    "{path} was deleted by {by} and changed by the other side (once settled, `git add` or `git rm` it: kept, it looks as Git left it)"
                ),
            );
            x["deleted_by"] = json!(by);
            x
        } else if path.starts_with("library/models/") {
            // Binary to Git: settled, it is either side's bytes.
            if file.is_some() && file == u.theirs && u.theirs != u.ours {
                unstaged.push(path.clone());
                continue;
            }
            let mut x = item(
                format!("{path}#"),
                "merge_unparsed",
                vec![path.clone()],
                what,
                "both",
                format!("{path} is a model file, which Git doesn't merge: take one side's bytes"),
            );
            for (k, side) in [("base", &u.base), ("ours", &u.ours), ("theirs", &u.theirs)] {
                if let Some(b) = side {
                    x[k] = json!({"blake3": blake3::hash(b).to_hex().to_string()});
                }
            }
            x["choices"] = json!(["ours", "theirs"]);
            conflicts.push(x);
            continue;
        } else {
            match file.as_deref().map(json_of) {
                Some(Some(v)) if v.get(ryu_git::value::CONFLICTS).is_some() => continue,
                Some(Some(_)) => {
                    unstaged.push(path.clone());
                    continue;
                }
                _ => item(
                    format!("{path}#"),
                    "merge_unparsed",
                    vec![path.clone()],
                    what,
                    "both",
                    format!(
                        "{path} couldn't be merged by value (a version isn't a ryueda file this build reads, or ryueda's merge driver isn't installed: `ryueda git install`), so Git merged it as lines"
                    ),
                ),
            }
        };
        for (k, side) in [("base", &u.base), ("ours", &u.ours), ("theirs", &u.theirs)] {
            if let Some(s) = shown(side.as_deref()) {
                x[k] = s;
            }
        }
        x["choices"] = json!(["ours", "theirs"]);
        conflicts.push(x);
    }
    (conflicts, unstaged)
}

/// The merge's three sides' files, from its commits; the base's are
/// empty when the sides share no ancestor.
pub struct Sides {
    pub base: Files,
    pub ours: Files,
    pub theirs: Files,
}

pub(crate) fn sides(root: &Path, state: &MergeState) -> Result<Sides> {
    let read = |c: Option<&String>| -> Result<Files> {
        match c {
            Some(c) => Ok(own(&crate::git::revision(root, c)?.files)),
            None => Ok(Files::new()),
        }
    };
    Ok(Sides {
        base: read(state.base.as_ref())?,
        ours: read(Some(&state.ours))?,
        theirs: read(Some(&state.theirs))?,
    })
}

/// A side's layout at `path`: an empty one where the side has no file.
fn layout_on(files: &Files, path: &str) -> Result<Layout> {
    match files.get(path) {
        None => Ok(Layout::default()),
        Some(b) => crate::schem::read_layout(b, path),
    }
}

/// Block `id`'s layout merged three ways over the merged connectivity:
/// the block as ryusch reads it (the merged instructions' notes filled),
/// each side's layout, and what `ryusch::merge` makes of them.
pub(crate) struct BlockMerge {
    pub built: crate::schem::Built,
    pub base: Layout,
    pub ours: Layout,
    pub theirs: Layout,
    pub merged: ryusch::merge::Merged,
}

pub(crate) fn block_merge(p: &Project, id: &Id, sides: &Sides) -> Result<BlockMerge> {
    let path = crate::schem::layout_path(id);
    let b = p.conn.blocks.get(id).ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("block {id} isn't in the merged project"),
        )
        .with("block", id)
    })?;
    let mut built = crate::schem::build(p, b)?;
    let base = layout_on(&sides.base, &path)?;
    let ours = layout_on(&sides.ours, &path)?;
    let theirs = layout_on(&sides.theirs, &path)?;
    let merged = ryusch::merge::merge(&built.input, &base, &ours, &theirs);
    // The merged instructions' notes, as `schem::lay` fills a file's.
    built.input.instructions = merged.layout.instructions.clone();
    let _ = crate::schem::fill_notes(p, b, &mut built.input);
    Ok(BlockMerge {
        built,
        base,
        ours,
        theirs,
        merged,
    })
}

/// `layout` for block `id`, laid out once more over `files` with it
/// written, as a later status will read it: so what a resolution writes
/// is current.
fn current(root: &Path, files: &Files, id: &Id, layout: &Layout) -> Result<Layout> {
    let mut files = files.clone();
    files.insert(
        crate::schem::layout_path(id),
        crate::schem::layout_text(layout).into_bytes().into(),
    );
    let p = project_over(root, &files)?;
    let b = p.conn.blocks.get(id).ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("block {id} isn't in the merged project"),
        )
        .with("block", id)
    })?;
    Ok(
        crate::schem::lay(&p, b, None, &[], ryusch::input::Relayout::None)?
            .outcome
            .layout,
    )
}

/// The project loaded over `files` (a session's files with a batch's
/// changes), its aliases resolved as the manifest there names them.
pub(crate) fn project_over(root: &Path, files: &Files) -> Result<Project> {
    let manifest = files
        .get(crate::project::MANIFEST)
        .map(|b| crate::project::Manifest::read(b))
        .transpose()?
        .ok_or_else(|| Error::new(Code::ProjectNotFound, "the merge left no manifest"))?;
    Project::load_from(
        root,
        files,
        &crate::project::resolve(root, &manifest),
        &crate::pin::Pins::default(),
    )
}

/// What settling a layout needs beyond the files: the project's folder,
/// the merge, and the merged project (`None` when it doesn't load).
pub(crate) struct Merging<'a> {
    pub root: &'a Path,
    pub state: &'a MergeState,
    pub project: Option<&'a Project>,
    /// Each board's unwaived error IDs before the batch: a board repair
    /// may not add one (plan 14.C).
    pub board_errors: BTreeMap<Id, BTreeSet<String>>,
}

/// The blocks whose layout file holds a pending entry (the driver's).
fn pending(working: &Files) -> Vec<Id> {
    working
        .iter()
        .filter_map(|(path, bytes)| {
            let b = path.strip_prefix("blocks/")?.strip_suffix("/layout.json")?;
            let v = json_of(bytes)?;
            ryu_git::value::record(&v)
                .get("")
                .filter(|c| c.kind == Kind::LayoutPending)?;
            Id::parse(b, "block").ok()
        })
        .collect()
}

/// Whether the file at `path` can move block `block`'s drawing: the
/// block's own files, every block's `block.json` (an instance's ports),
/// and everything outside `blocks/` (rails, the library, the style, the
/// manifest's sheet) but ERC's, lint's and sourcing's settings and the
/// attributes.
pub(crate) fn affects(path: &str, block: &str) -> bool {
    // Boards never change a schematic (design 732).
    if path.starts_with("boards/") {
        return false;
    }
    match path.strip_prefix("blocks/") {
        Some(rest) => {
            rest.strip_prefix(block).is_some_and(|r| r.starts_with('/'))
                || rest.ends_with("/block.json")
        }
        None => !matches!(
            path,
            crate::project::ERC
                | crate::project::LINT
                | crate::project::PARTS
                | crate::project::ATTRIBUTES
        ),
    }
}

/// Whether `a` and `b` agree on every file block `block`'s drawing reads.
fn same(a: &Files, b: &Files, block: &str) -> bool {
    a.keys()
        .chain(b.keys())
        .filter(|p| affects(p, block))
        .all(|p| a.get(p) == b.get(p))
}

/// The layout items: pending, conflicting by area, or stale (see the
/// module's doc and design 518's phase 6). `blocked` when other
/// conflicts are listed: no layout merges until they settle.
fn layouts(
    root: &Path,
    state: &MergeState,
    working: &Files,
    project: Option<&Project>,
    blocked: bool,
) -> Result<Vec<Value>> {
    let pending = pending(working);
    let mut out = Vec::new();
    let waiting = |id: &Id, why: String| {
        let mut x = item(
            format!("{id}#layout"),
            "layout_pending",
            vec![crate::schem::layout_path(id)],
            json!({"block": id, "refs": []}),
            "both",
            why,
        );
        x["choices"] = json!(["ours", "theirs"]);
        x
    };
    let Some(p) = project.filter(|_| !blocked) else {
        for id in &pending {
            out.push(waiting(id, format!(
                "both sides changed block {id}'s layout: it merges once the merge's other conflicts are settled (or take one side's whole)"
            )));
        }
        return Ok(out);
    };
    if pending.is_empty() && p.conn.blocks.values().all(|b| b.layout.is_none()) {
        return Ok(out);
    }
    let sides = sides(root, state)?;
    for id in &pending {
        let path = crate::schem::layout_path(id);
        let m = match block_merge(p, id, &sides) {
            Ok(m) => m,
            Err(e) => {
                let mut x = waiting(
                    id,
                    format!(
                        "both sides changed block {id}'s layout, and the merged block can't be laid out yet: {}",
                        e.message
                    ),
                );
                x["error"] = json!(e);
                out.push(x);
                continue;
            }
        };
        if m.merged.conflicts.is_empty() {
            let mut x = item(
                format!("{id}#layout"),
                "layout_stale",
                vec![path],
                json!({"block": id, "refs": []}),
                "both",
                format!(
                    "both sides changed block {id}'s layout in separate areas: merge them over the merged connectivity (repair merge)"
                ),
            );
            x["choices"] = json!(["ours", "theirs"]);
            x["repairs"] = json!([{"id": "merge", "summary": format!(
                "merge both sides' layouts of block {id} and lay it out over them, incrementally"
            )}]);
            out.push(x);
            continue;
        }
        let ids: Vec<String> = (1..=m.merged.conflicts.len())
            .map(|n| format!("{id}#area:{n}"))
            .collect();
        for (i, c) in m.merged.conflicts.iter().enumerate() {
            let refs: BTreeSet<String> = c
                .ours
                .iter()
                .chain(&c.theirs)
                .filter_map(|k| crate::schem::key_ref(id, k))
                .collect();
            let sheets: Vec<&String> = c.areas.keys().collect();
            let mut x = item(
                ids[i].clone(),
                "layout_conflict",
                vec![path.clone()],
                json!({"block": id, "sheets": sheets, "refs": refs}),
                "both",
                format!(
                    "both sides changed this area of block {id}'s layout ({} key(s) ours, {} theirs); settle every area of the block in one resolve",
                    c.ours.len(),
                    c.theirs.len()
                ),
            );
            x["areas"] = json!(c.areas);
            x["keys"] = json!({"ours": c.ours, "theirs": c.theirs});
            x["with"] = json!(ids);
            x["choices"] = json!(["ours", "theirs"]);
            x["repairs"] = json!([{"id": "relayout", "summary":
                "lay this area out again from the base layout, with the merged connectivity and both sides' instructions"}]);
            out.push(x);
        }
        // One side's whole file instead (#995, question 1927).
        let mut w = item(
            format!("{id}#layout"),
            "layout_whole",
            vec![path.clone()],
            json!({"block": id, "refs": []}),
            "both",
            format!(
                "or take one side's whole layout of block {id} in place of its {} area(s): what the other side added is then placed by the engine, and the side's places stay",
                ids.len()
            ),
        );
        w["with"] = json!(ids);
        w["choices"] = json!(["ours", "theirs"]);
        out.push(w);
    }
    // Blocks no record names whose drawing the merge moved past.
    for (id, b) in &p.conn.blocks {
        if pending.contains(id) || !matches!(b.layout, Some(Ok(_))) {
            continue;
        }
        if same(working, &sides.ours, id.as_str()) || same(working, &sides.theirs, id.as_str()) {
            continue;
        }
        let path = crate::schem::layout_path(id);
        let laid = crate::schem::lay(p, b, None, &[], ryusch::input::Relayout::None);
        if laid.as_ref().is_ok_and(|l| !l.stale && l.invalid.is_none()) {
            continue;
        }
        let kept = working.get(&path);
        let cause = if kept == sides.ours.get(&path) {
            "theirs"
        } else if kept == sides.theirs.get(&path) {
            "ours"
        } else {
            "both"
        };
        let mut x = item(
            format!("{id}#layout"),
            "layout_stale",
            vec![path],
            json!({"block": id, "refs": []}),
            cause,
            format!(
                "block {id}'s layout no longer matches the merged connectivity: lay it out again (repair relayout), or the next write will, in someone else's diff"
            ),
        );
        match laid {
            Ok(_) => {
                x["repairs"] = json!([{"id": "relayout", "summary": format!(
                    "lay block {id} out over its file, incrementally"
                )}]);
            }
            Err(e) => x["error"] = json!(e),
        }
        out.push(x);
    }
    Ok(out)
}

/// What `merge.status` is kept by: the merge Git is in, the index's
/// stamp and the working files' digest; `None` outside a repository or a
/// merge.
pub fn key(session: &Session) -> Option<String> {
    let repo = Repo::open(session.root()).ok()??;
    let state = match repo.merge_state() {
        Ok(Some(s)) => format!("{}:{}:{}:{:?}", s.step.as_str(), s.ours, s.theirs, s.base),
        Ok(None) => return None,
        Err(e) => format!("error:{}", e.message),
    };
    Some(format!(
        "{state}:{}:{}",
        repo.index_stamp(),
        session.digest()
    ))
}

/// What a failed status is asked again on: the files Git keeps while it
/// waits, by size and time.
pub fn retry_stamp(session: &Session) -> String {
    match Repo::open(session.root()) {
        Ok(Some(repo)) => repo.merge_stamp(),
        _ => String::new(),
    }
}

/// The reference an `already_failing` entry is listed by: a finding's ID
/// (ERC's and DRC's), `board:<id>` for a board that didn't check, else a
/// fault's `<path>#<pointer>`.
fn failing_ref(x: &Value) -> String {
    if let Some(id) = x["id"].as_str() {
        return id.to_owned();
    }
    if let Some(b) = x["board"].as_str() {
        return format!("board:{b}");
    }
    let d = &x["details"];
    format!(
        "{}#{}",
        d["path"].as_str().unwrap_or_default(),
        d["pointer"].as_str().unwrap_or_default()
    )
}

/// `already_failing` as `merge status` answers it (#861): how many, and
/// per code how many with the first three references and the line the
/// panel shows, most first, then by code; with `full`, every entry under
/// `items` too.
pub(crate) fn grouped(list: &[Value], full: bool) -> Value {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for x in list {
        by.entry(x["code"].as_str().unwrap_or("unknown").to_owned())
            .or_default()
            .push(failing_ref(x));
    }
    let mut codes: Vec<(String, Vec<String>)> = by.into_iter().collect();
    codes.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let by_code: Vec<Value> = codes
        .into_iter()
        .map(|(code, mut refs)| {
            refs.sort();
            let first: Vec<String> = refs.iter().take(3).cloned().collect();
            let more = if refs.len() > 3 { ", …" } else { "" };
            let line = format!("{code} × {}: {}{more}", refs.len(), first.join(", "));
            json!({"code": code, "count": refs.len(), "first": first, "line": line})
        })
        .collect();
    let mut v = json!({"count": list.len(), "by_code": by_code});
    if full {
        v["items"] = json!(list);
    }
    v
}

/// A status as answered: `already_failing` grouped ([`grouped`]).
fn answered(mut v: Value, full: bool) -> Value {
    let list = v["already_failing"].as_array().cloned().unwrap_or_default();
    v["already_failing"] = grouped(&list, full);
    v
}

/// `merge.status`: what the merge in progress leaves to settle, kept by
/// [`key`]; `already_failing` grouped, with every entry under `full`.
pub fn status_with(session: &mut Session, full: bool) -> Result<Value> {
    Ok(answered(kept(session)?, full))
}

/// [`status_with`], grouped only.
pub fn status(session: &mut Session) -> Result<Value> {
    status_with(session, false)
}

/// What `merge.status` holds, `already_failing` in full. Kept by [`key`],
/// so asking again about the same state costs nothing; a dry run's files
/// aren't the ones the key is taken from (ryueda 15.A: every write is one
/// until kept), so nothing is cached then.
fn kept(session: &mut Session) -> Result<Value> {
    let key = if session.is_dry() { None } else { key(session) };
    if let (Some(k), Some((was, v))) = (&key, &session.merge_status)
        && k == was
    {
        return Ok(v.clone());
    }
    let root = session.root().to_path_buf();
    let (repo, state) = merging(&root)?;
    // Each merged board's check, as the session keeps it (plan 14.C).
    let ids: Vec<Id> = session.project().boards.keys().cloned().collect();
    let boards: crate::board::clash::Checks = ids
        .into_iter()
        .map(|id| {
            let c = session.board_check(&id);
            (id, c)
        })
        .collect();
    let full = session.snapshot();
    let working = own(&full);
    let v = findings(
        &root,
        &repo,
        &state,
        &working,
        &full,
        Some(session.project()),
        &boards,
    )?;
    if let Some(k) = key {
        session.merge_status = Some((k, v.clone()));
    }
    Ok(v)
}

/// Everything that blocks the merge's commit, from the project's own
/// working files (`full`: with its aliases'); `project` is the project
/// loaded over them, `None` when it doesn't load (its manifest holds a
/// record).
fn findings(
    root: &Path,
    repo: &Repo,
    state: &MergeState,
    working: &Files,
    full: &Files,
    project: Option<&Project>,
    boards: &crate::board::clash::Checks,
) -> Result<Value> {
    let paths = repo.unmerged()?;
    let mut unstaged = repo.unstaged(working)?;
    let untracked = repo.untracked(working)?;
    // The sides, read only when a collision keep_both could settle is
    // listed (#860).
    let needs_sides = working.iter().any(|(path, bytes)| {
        crate::clash::collided(path).is_some()
            && json_of(bytes).is_some_and(|v| {
                ryu_git::value::record(&v)
                    .get("")
                    .is_some_and(|c| c.kind == Kind::IdCollision)
            })
    });
    let collided_sides = if needs_sides {
        Some(sides(root, state)?)
    } else {
        None
    };
    let mut conflicts = records(working, collided_sides.as_ref());
    let (more, settled) = unmerged(working, &paths);
    conflicts.extend(more);
    if let Some(p) = project {
        label_parts(&mut conflicts, p);
    }
    unstaged.extend(settled);
    unstaged.sort();
    unstaged.dedup();
    let blocked = !conflicts.is_empty();
    // What the merged project holds that neither side did: judged only
    // once every file merged and the project loads.
    let mut found = crate::clash::Found::default();
    if let (false, Some(p)) = (blocked, project) {
        found = crate::clash::find(root, state, p, full, boards)?;
    }
    let held = blocked || !found.clashes.is_empty();
    conflicts.extend(std::mem::take(&mut found.clashes));
    conflicts.extend(std::mem::take(&mut found.faults));
    conflicts.extend(layouts(root, state, working, project, held)?);
    // What the merge broke in PDM, once every file merged.
    if !blocked {
        conflicts.extend(pdm_broke(root, repo, state, working)?);
    }
    // Duplicate work (#1362): components both sides added (report 1392)
    // and copper on each merged board; warnings with repairs.
    let mut warnings = std::mem::take(&mut found.warnings);
    if let (false, Some(_)) = (blocked, project) {
        let s = sides(root, state)?;
        for mut x in crate::duplicate::find(working, &s) {
            crate::duplicate::plan(&mut x, working, &s, boards);
            warnings.push(x);
        }
        warnings.extend(crate::duplicate::library_find(working, &s));
        for (id, check) in boards {
            if let Ok(c) = check {
                warnings.extend(crate::board::redundant::judge(root, id, c, &s, full));
            }
        }
    }
    conflicts.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    // What wasn't judged yet, and until what (#1360).
    const JUDGED: [&str; 4] = ["semantic", "boards", "pdm", "layouts"];
    let held_back = |what: &[&str], until: &str| -> Vec<Value> {
        what.iter()
            .map(|w| json!({"judgement": w, "until": until}))
            .collect()
    };
    let pending = if project.is_none() {
        held_back(&JUDGED, "manifest")
    } else if blocked {
        held_back(&JUDGED, "records")
    } else if held {
        held_back(&["layouts"], "clashes")
    } else {
        Vec::new()
    };
    let next = (!pending.is_empty()).then(|| {
        let then = if blocked || project.is_none() {
            "designators, nets, boards and layouts are judged"
        } else {
            "layouts are merged"
        };
        format!(
            "settle these {} item(s); then {then} and more items may follow",
            conflicts.len()
        )
    });
    let commit = |c: Option<&String>| json!({ "commit": c });
    let mut out = json!({
        "step": state.step.as_str(),
        "ours": commit(Some(&state.ours)),
        "theirs": commit(Some(&state.theirs)),
        "base": commit(state.base.as_ref()),
        "clean": conflicts.is_empty(),
        "conflicts": conflicts,
        "already_failing": found.already,
        "warnings": warnings,
        "unstaged": unstaged,
        "untracked": untracked,
        "pending": pending,
    });
    if let Some(next) = next {
        out["next"] = json!(next);
    }
    Ok(out)
}

/// A file's JSON from the files being written.
fn file_json(files: &Files, path: &str) -> Result<Value> {
    files
        .get(path)
        .and_then(|b| json_of(b))
        .ok_or_else(|| Error::new(Code::ConflictNotFound, format!("{path} isn't readable now")))
}

/// Settles the conflict at `pointer` of `path`'s record with `x`, in
/// `files`: the value put in place ([`crate::merge::settle`]), the entry
/// gone from the record (and the record with its last entry), the file
/// canonical at the lowest format.
pub(crate) fn settle_record(
    files: &mut Files,
    path: &str,
    pointer: &str,
    kind: Kind,
    x: Option<Value>,
) -> Result<()> {
    let v = file_json(files, path)?;
    let mut record = ryu_git::value::record(&v);
    if record.remove(pointer).is_none() {
        return Err(Error::new(
            Code::ConflictNotFound,
            format!("{path} has no conflict at {pointer} now"),
        )
        .with("conflict", format!("{path}#{pointer}")));
    }
    let mut plain = v;
    if let Some(o) = plain.as_object_mut() {
        o.remove(ryu_git::value::CONFLICTS);
    }
    let out = ryu_git::value::Merged {
        value: crate::merge::settle(&plain, pointer, kind, x),
        conflicts: record,
    }
    .to_json();
    files.insert(
        path.to_owned(),
        crate::canonical::to_string(&out).into_bytes().into(),
    );
    Ok(())
}

/// Whether item `x` offers `choice`.
fn offers(x: &Value, choice: &str) -> bool {
    x["choices"]
        .as_array()
        .is_some_and(|c| c.iter().any(|y| y == choice))
}

/// The item `id` of a status, or `conflict_not_found`.
fn find<'a>(now: &'a Value, id: &str) -> Result<&'a Value> {
    // A board_redundant warning is settled by its ID too (#1362).
    ["conflicts", "warnings"]
        .iter()
        .flat_map(|k| now[*k].as_array().into_iter().flatten())
        .find(|c| c["id"] == id)
        .ok_or_else(|| {
            Error::new(
                Code::ConflictNotFound,
                format!("the merge has no conflict {id} now; run merge status"),
            )
            .with("conflict", id)
        })
}

/// Settles each of `resolutions`, in order, in `files`: every conflict
/// must be in `now` (the status) and every choice one it offers. Answers
/// the IDs settled.
fn settle(
    repo: &Repo,
    now: &Value,
    files: &mut Files,
    resolutions: &[crate::proto::Resolution],
    at: &Merging,
) -> Result<Settled> {
    let unmerged = repo.unmerged()?;
    let mut resolved = Vec::new();
    // A block's areas (by number) and what each takes; a stale block's repair.
    let mut areas: BTreeMap<String, BTreeMap<usize, ryusch::merge::Repair>> = BTreeMap::new();
    let mut stale: Vec<(String, String)> = Vec::new();
    // Blocks taken whole from one side (#995): block, side, its areas.
    let mut whole: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut replaced: Vec<String> = Vec::new();
    // Semantic items' repairs, applied in order once every one is found.
    let mut semantic: Vec<(Value, String)> = Vec::new();
    // Board repairs (plan 14.C), applied after the semantic ones.
    let mut boards: Vec<(Value, String)> = Vec::new();
    for r in resolutions {
        let found = find(now, &r.conflict)?;
        let kind = found["kind"].as_str().unwrap_or_default();
        let path = found["files"][0].as_str().unwrap_or_default().to_owned();
        let usage = |why: String| Error::new(Code::Usage, why).with("conflict", &r.conflict);
        match (kind, r.choice.as_str()) {
            ("value" | "delete_edit" | "order" | "id_collision", "ours" | "theirs" | "value")
                if offers(found, r.choice.as_str()) =>
            {
                let x = match r.choice.as_str() {
                    "value" => Some(
                        r.value
                            .clone()
                            .ok_or_else(|| usage("choice value needs a value".to_owned()))?,
                    ),
                    side => found.get(side).cloned(),
                };
                let pointer = found["pointer"].as_str().unwrap_or_default();
                let kind = Kind::parse(kind).expect("a record's kind");
                settle_record(files, &path, pointer, kind, x)?;
            }
            ("modify_delete" | "merge_unparsed", side @ ("ours" | "theirs")) => {
                let bytes = match unmerged.get(&path) {
                    Some(u) if side == "ours" => u.ours.clone(),
                    Some(u) => u.theirs.clone(),
                    // Kept and staged: the file as it is now, unless the
                    // side chosen deleted it.
                    None if found["deleted_by"] == side => None,
                    None => files.get(&path).map(|b| b.to_vec()),
                };
                match bytes {
                    Some(b) => {
                        files.insert(path.clone(), b.into());
                    }
                    None => {
                        files.remove(&path);
                    }
                }
            }
            ("layout_pending" | "layout_stale", side @ ("ours" | "theirs"))
                if found["choices"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|x| x == side)) =>
            {
                let commit = if side == "ours" {
                    &at.state.ours
                } else {
                    &at.state.theirs
                };
                let rel = crate::source::join(repo.prefix().trim_end_matches('/'), &path);
                match repo.file_at(commit, &rel)? {
                    Some(b) => {
                        files.insert(path.clone(), b.into());
                    }
                    None => {
                        files.remove(&path);
                    }
                }
            }
            ("layout_whole", side @ ("ours" | "theirs")) => {
                let block = r.conflict.trim_end_matches("#layout").to_owned();
                let with: Vec<String> = found["with"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect();
                whole.push((block, side.to_owned(), with));
            }
            ("layout_conflict", "ours" | "theirs" | "repair") => {
                let repair = match (r.choice.as_str(), r.repair.as_deref()) {
                    ("ours", _) => ryusch::merge::Repair::Ours,
                    ("theirs", _) => ryusch::merge::Repair::Theirs,
                    (_, Some("relayout")) => ryusch::merge::Repair::Relayout,
                    _ => {
                        return Err(Error::new(
                            Code::RepairConflict,
                            format!(
                                "{} has no repair {:?}: its repair is relayout",
                                r.conflict, r.repair
                            ),
                        )
                        .with("conflict", &r.conflict));
                    }
                };
                let (block, n) = r.conflict.split_once("#area:").unwrap_or_default();
                let n: usize = n.parse().unwrap_or_default();
                areas.entry(block.to_owned()).or_default().insert(n, repair);
            }
            ("refdes_clash" | "name_clash" | "delete_edit" | "id_collision", "repair") => {
                semantic.push((found.clone(), r.repair.clone().unwrap_or_default()));
            }
            ("component_redundant" | "same_part", "repair") => {
                semantic.push((found.clone(), r.repair.clone().unwrap_or_default()));
            }
            ("board_redundant", "repair") => {
                boards.push((found.clone(), r.repair.clone().unwrap_or_default()));
            }
            ("board_clash", "repair") => {
                boards.push((found.clone(), r.repair.clone().unwrap_or_default()));
            }
            ("pdm_broke", "repair") if r.repair.as_deref() == Some("withdraw") => {
                let Some(withdrawn) = found["repairs"][0]["files"][0].as_str() else {
                    return Err(Error::new(
                        Code::RepairConflict,
                        format!("{} has no withdraw now: run merge status again", r.conflict),
                    )
                    .with("conflict", &r.conflict));
                };
                files.remove(withdrawn);
            }
            ("layout_stale", "repair") => {
                let id = r.repair.clone().unwrap_or_default();
                if !found["repairs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|x| x["id"] == id.as_str())
                {
                    return Err(Error::new(
                        Code::RepairConflict,
                        format!(
                            "no repair {id} for {} now: run merge status again",
                            r.conflict
                        ),
                    )
                    .with("repair", id));
                }
                let block = r.conflict.split('#').next().unwrap_or_default().to_owned();
                stale.push((block, id));
            }
            (_, choice) => {
                let offered: Vec<&str> = found["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .chain(
                        found["repairs"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|x| x["id"].as_str()),
                    )
                    .collect();
                // #1615: an item that offers nothing says how it settles.
                let message = if offered.is_empty() {
                    format!(
                        "{} ({kind}) offers no choice or repair, so {choice:?} can't settle it: it settles when the project no longer has the fault (edit it, or settle the merge item it stems from), then `ryueda merge status` again",
                        r.conflict
                    )
                } else {
                    format!(
                        "{} ({kind}) can't be settled by {choice:?}; it takes {}",
                        r.conflict,
                        offered.join(", ")
                    )
                };
                return Err(Error::new(Code::InvalidParam, message)
                    .with("conflict", &r.conflict)
                    .with("choice", choice));
            }
        }
        resolved.push(r.conflict.clone());
    }
    // keep_both's partners settle together (#860): one choice for all,
    // the rest added when one asks for keep_both.
    let chosen: BTreeMap<&str, (&str, Option<&str>)> = resolutions
        .iter()
        .map(|r| {
            (
                r.conflict.as_str(),
                (r.choice.as_str(), r.repair.as_deref()),
            )
        })
        .collect();
    let mut added: Vec<Value> = Vec::new();
    for r in resolutions {
        let found = find(now, &r.conflict)?;
        let with: Vec<&str> = found["with"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if found["kind"] != "id_collision" || with.is_empty() {
            continue;
        }
        let mine = (r.choice.as_str(), r.repair.as_deref());
        let differ: Vec<&str> = with
            .iter()
            .copied()
            .filter(|w| chosen.get(w).is_some_and(|c| *c != mine))
            .collect();
        if !differ.is_empty() {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "{} and {} are settled together, with one choice",
                    r.conflict,
                    differ.join(", ")
                ),
            )
            .with("conflict", &r.conflict)
            .with("with", &with));
        }
        if r.repair.as_deref() == Some("keep_both") {
            for w in with.iter().filter(|w| !chosen.contains_key(*w)) {
                if !added.iter().any(|x| x["id"] == *w) {
                    added.push(find(now, w)?.clone());
                }
            }
        }
    }
    for x in added {
        resolved.push(x["id"].as_str().unwrap_or_default().to_owned());
        semantic.push((x, "keep_both".to_owned()));
    }
    for (block, _, _) in &whole {
        if areas.contains_key(block) {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "block {block}'s whole layout and its areas are settled one way or the other, not both in one batch"
                ),
            )
            .with("block", block));
        }
    }
    if !semantic.is_empty() {
        // The files before the repairs: a kept placement's board is
        // judged against them with every keep_both record taken as ours'.
        let pre = files.clone();
        let sides = sides(at.root, at.state)?;
        for (x, id) in &semantic {
            crate::clash::repair(at.root, files, x, id, &sides)?;
        }
        // A repair may not add an error the merge didn't have.
        if let Some(p) = at.project {
            let after = project_over(at.root, files)?;
            let added = crate::write::added_errors(&p.faults(), &after.faults());
            if !added.is_empty() {
                return Err(crate::write::refused("the repairs", &added));
            }
        }
        // A kept placement may not add a board error (plan 14.C's rule).
        let touched: BTreeSet<&str> = semantic
            .iter()
            .filter_map(|(x, _)| x["concerns"]["board"].as_str())
            .collect();
        if !touched.is_empty() {
            let p = project_over(at.root, files)?;
            let mut ours_only = pre;
            for (x, rep) in &semantic {
                if rep == "keep_both"
                    && let Some(path) = x["files"][0].as_str()
                {
                    settle_record(
                        &mut ours_only,
                        path,
                        "",
                        Kind::IdCollision,
                        x.get("ours").cloned(),
                    )?;
                }
            }
            let q = project_over(at.root, &ours_only)?;
            for b in touched {
                let id = Id::parse(b, "board")?;
                if let Some(bf) = p.boards.get(&id) {
                    let found = crate::board::drc::check(&p, bf)?.findings;
                    let before = match q.boards.get(&id) {
                        Some(qf) => crate::board::drc::check(&q, qf)?.findings,
                        None => Vec::new(),
                    };
                    crate::board::clash::refuse_new(b, &found, &before)?;
                }
            }
        }
    }
    if !boards.is_empty() {
        let sides = sides(at.root, at.state)?;
        for (x, id) in &boards {
            crate::clash::repair(at.root, files, x, id, &sides)?;
        }
        // A batch may not add a board error the merge didn't have.
        let p = project_over(at.root, files)?;
        let touched: BTreeSet<&str> = boards
            .iter()
            .filter_map(|(x, _)| x["concerns"]["board"].as_str())
            .collect();
        for b in touched {
            let id = Id::parse(b, "board")?;
            if let Some(bf) = p.boards.get(&id) {
                let found = crate::board::drc::check(&p, bf)?.findings;
                let before = at.board_errors.get(&id).cloned().unwrap_or_default();
                crate::board::clash::refuse_added(b, &found, &before)?;
            }
        }
    }
    if areas.is_empty() && stale.is_empty() && whole.is_empty() {
        return Ok(Settled { resolved, replaced });
    }
    let p = at.project.ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            "a layout merges over the merged project, which doesn't load yet: settle ryueda.json first",
        )
    })?;
    let sides = sides(at.root, at.state)?;
    for (block, chosen) in &areas {
        let listed: Vec<&str> = now["conflicts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["id"].as_str())
            .filter(|c| c.starts_with(&format!("{block}#area:")))
            .collect();
        if chosen.len() != listed.len() {
            let named: BTreeSet<String> =
                chosen.keys().map(|n| format!("{block}#area:{n}")).collect();
            let rest: Vec<&str> = listed
                .iter()
                .copied()
                .filter(|c| !named.contains(*c))
                .collect();
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "block {block}'s layout areas are settled together: add {}",
                    rest.join(", ")
                ),
            )
            .with("block", block)
            .with("areas", &listed));
        }
        let id = Id::parse(block, "block")?;
        let m = block_merge(p, &id, &sides)?;
        if m.merged.conflicts.len() != listed.len() {
            return Err(Error::new(
                Code::RepairConflict,
                format!(
                    "block {block}'s layout merges into other areas now: run merge status again"
                ),
            )
            .with("block", block));
        }
        let repairs: Vec<ryusch::merge::Repair> = chosen.values().copied().collect();
        let out = ryusch::merge::resolve(
            &m.built.input,
            &m.base,
            &m.ours,
            &m.theirs,
            &m.merged,
            &repairs,
        )
        .map_err(|refused| crate::schem::refusal(&id, refused))?;
        let l = current(at.root, files, &id, &out.layout)?;
        files.insert(
            crate::schem::layout_path(&id),
            crate::schem::layout_text(&l).into_bytes().into(),
        );
    }
    for (block, repair) in &stale {
        let id = Id::parse(block, "block")?;
        let layout = if repair == "merge" {
            let m = block_merge(p, &id, &sides)?;
            ryusch::merge::resolve(&m.built.input, &m.base, &m.ours, &m.theirs, &m.merged, &[])
                .map_err(|refused| crate::schem::refusal(&id, refused))?
                .layout
        } else {
            let b = p.conn.blocks.get(&id).ok_or_else(|| {
                Error::new(Code::NotFound, format!("no block {block}")).with("block", block)
            })?;
            crate::schem::lay(p, b, None, &[], ryusch::input::Relayout::None)?
                .outcome
                .layout
        };
        let l = current(at.root, files, &id, &layout)?;
        files.insert(
            crate::schem::layout_path(&id),
            crate::schem::layout_text(&l).into_bytes().into(),
        );
    }
    for (block, side, with) in &whole {
        let id = Id::parse(block, "block")?;
        let path = crate::schem::layout_path(&id);
        let commit = if side == "ours" {
            &at.state.ours
        } else {
            &at.state.theirs
        };
        let rel = crate::source::join(repo.prefix().trim_end_matches('/'), &path);
        let layout = match repo.file_at(commit, &rel)? {
            Some(b) => crate::schem::read_layout(&b, &path)?,
            None => Layout::default(),
        };
        // Laid out once over the merged files: what the other side added
        // is placed, and the side's places stay.
        let l = current(at.root, files, &id, &layout)?;
        files.insert(path, crate::schem::layout_text(&l).into_bytes().into());
        replaced.extend(with.iter().cloned());
    }
    Ok(Settled { resolved, replaced })
}

/// What one `settle` settled: the items asked, and the areas a whole
/// layout replaced (#995).
pub(crate) struct Settled {
    pub resolved: Vec<String>,
    pub replaced: Vec<String>,
}

/// [`changes`]' answer: the change list, the deletions and the bytes.
type Changes = (
    Vec<Value>,
    crate::write::Writes,
    Vec<(String, std::sync::Arc<[u8]>)>,
);

/// What `files` changed from `before`: the answer's change list, the
/// deletions and the bytes written, for `write::commit_with` (ryueda
/// 15.A).
fn changes(before: &Files, files: &Files) -> Changes {
    let mut list = Vec::new();
    let mut gone = crate::write::Writes::default();
    let mut blobs = Vec::new();
    for (path, bytes) in files {
        if before.get(path) != Some(bytes) {
            blobs.push((path.clone(), bytes.clone()));
            list.push(json!({"path": path, "change": "written"}));
        }
    }
    for path in before.keys().filter(|p| !files.contains_key(*p)) {
        gone.delete(path.clone());
        list.push(json!({"path": path, "change": "deleted"}));
    }
    (list, gone, blobs)
}

/// Writes `changes`' files: a merge whose manifest holds a conflict
/// record has no session to commit through ([`unloaded`]).
fn put(
    root: &Path,
    gone: &crate::write::Writes,
    blobs: &[(String, std::sync::Arc<[u8]>)],
) -> Result<()> {
    for (path, bytes) in blobs {
        crate::source::write_atomic(&crate::session::path_of(root, path), &bytes[..])?;
    }
    for path in gone.paths() {
        crate::source::remove_file(&crate::session::path_of(root, path))?;
    }
    Ok(())
}

/// The revision `--expect` names for `scope` ([`scope`]): a block's, or
/// the project's.
fn revision_of(p: &Project, scope: &str) -> Result<String> {
    if scope == "project" {
        return Ok(p.revision.clone());
    }
    if let Some(b) = scope.strip_prefix("board:") {
        let id = crate::id::Id::parse(b, "board")?;
        return p
            .boards
            .get(&id)
            .map(|x| x.revision.clone())
            .ok_or_else(|| {
                Error::new(Code::BoardNotFound, format!("no board {b}")).with("board", b)
            });
    }
    let id = crate::id::Id::parse(scope, "block")?;
    p.conn
        .blocks
        .get(&id)
        .map(|b| b.revision.clone())
        .ok_or_else(|| Error::new(Code::NotFound, format!("no block {scope}")).with("block", scope))
}

/// `merge.resolve`: settles each conflict as asked, in order, and writes
/// the files as one change, guarded by the revisions given. Every
/// conflict must be in the merge's status now, or nothing is written.
/// Answers what changed and the new status.
pub fn resolve(
    session: &mut Session,
    resolutions: &[crate::proto::Resolution],
    expected: &BTreeMap<String, String>,
) -> Result<Value> {
    for (scope, rev) in expected {
        let actual = revision_of(session.project(), scope)?;
        crate::server::check_revision(scope, &actual, Some(rev))?;
    }
    let root = session.root().to_path_buf();
    let now = kept(session)?;
    let (repo, state) = merging(&root)?;
    // The boards the batch's items concern, and each board's findings
    // before it (plan 14.C).
    let mut befores: BTreeMap<Id, Option<crate::board::drc::Found>> = BTreeMap::new();
    let mut board_errors = BTreeMap::new();
    // Each item asked and its keep_both partners (#860).
    let mut asked: Vec<String> = Vec::new();
    for r in resolutions {
        asked.push(r.conflict.clone());
        if let Ok(x) = find(&now, &r.conflict) {
            asked.extend(
                x["with"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|w| w.as_str().map(str::to_owned)),
            );
        }
    }
    for conflict in &asked {
        let Some(b) = find(&now, conflict)
            .ok()
            .and_then(|x| x["concerns"]["board"].as_str())
        else {
            continue;
        };
        let id = Id::parse(b, "board")?;
        if befores.contains_key(&id) {
            continue;
        }
        let found = crate::board::drc::now(session, &id);
        let errors: BTreeSet<String> = found
            .iter()
            .flat_map(|x| x.iter())
            .filter(|f| f.is_error())
            .map(|f| f.id.clone())
            .collect();
        board_errors.insert(id.clone(), errors);
        befores.insert(id, found);
    }
    let before = session.snapshot();
    let mut files = before.clone();
    let at = Merging {
        root: &root,
        state: &state,
        project: Some(session.project()),
        board_errors,
    };
    let done = settle(&repo, &now, &mut files, resolutions, &at)?;
    let (changes, gone, blobs) = changes(&before, &files);
    crate::write::commit_with(session, "merge resolve", gone, blobs)?;
    let mut deltas = serde_json::Map::new();
    for (id, found) in befores {
        deltas.insert(
            id.to_string(),
            crate::board::drc::delta(session, &id, found),
        );
    }
    Ok(json!({
        "resolved": done.resolved, "replaced": done.replaced, "changes": changes, "boards": deltas,
        "status": status(session)?,
    }))
}

/// `merge.status` or `merge.resolve` for a project that doesn't open (its
/// manifest holds a record): from the files alone, records and unmerged
/// paths only, the resolution written but not logged (no session holds
/// the project to log it against).
/// With `dry`, what a resolution would change, written nowhere (ryueda
/// 15.A).
pub fn unloaded(root: &Path, req: crate::proto::Request, dry: bool) -> Result<Value> {
    // `--expect` guards a revision, and a project that doesn't open has
    // none: refused, never written unguarded.
    if let crate::proto::Request::MergeResolve {
        expected_revisions, ..
    } = &req
        && !expected_revisions.is_empty()
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "--expect can't be checked while {} holds a merge's conflict record: the project has no revision until it is settled; resolve without --expect",
                crate::project::MANIFEST
            ),
        )
        .with("expected_revisions", expected_revisions));
    }
    let (repo, state) = merging(root)?;
    let working = own(&crate::session::current(root)?);
    let now = findings(
        root,
        &repo,
        &state,
        &working,
        &working,
        None,
        &Default::default(),
    )?;
    let crate::proto::Request::MergeResolve { resolutions, .. } = req else {
        return Ok(answered(now, false));
    };
    let mut files = working.clone();
    let at = Merging {
        root,
        state: &state,
        project: None,
        board_errors: BTreeMap::new(),
    };
    let done = settle(&repo, &now, &mut files, &resolutions, &at)?;
    let (changes, gone, blobs) = changes(&working, &files);
    if dry {
        return Ok(json!({
            "resolved": done.resolved, "replaced": done.replaced, "changes": changes,
            "status": answered(now, false), "unloaded": true, "dry_run": true,
        }));
    }
    put(root, &gone, &blobs)?;
    let after_files = own(&crate::session::current(root)?);
    let after = findings(
        root,
        &repo,
        &state,
        &after_files,
        &after_files,
        None,
        &Default::default(),
    )?;
    Ok(
        json!({"resolved": done.resolved, "replaced": done.replaced, "changes": changes, "status": answered(after, false), "unloaded": true}),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::manifest;

    #[test]
    fn concerns_and_scopes_are_reference_paths() {
        assert_eq!(
            concerns("blocks/b/components/r1.json", "/pins/3"),
            json!({"block": "b", "refs": ["b/r1/3"]})
        );
        assert_eq!(
            concerns("blocks/b/block.json", "/ports/p1/name"),
            json!({"block": "b", "refs": ["b/port:p1"]})
        );
        assert_eq!(
            concerns("blocks/b/instances/i1.json", ""),
            json!({"block": "b", "refs": ["b/instance:i1"]})
        );
        assert_eq!(concerns("erc.json", "/severity/x"), json!({"refs": []}));
        // A board's objects (#2159).
        for (path, refs) in [
            ("boards/main/placements/s1.u1.json", json!(["main:s1/u1"])),
            ("boards/main/tracks/t1.json", json!(["main:track/t1"])),
            ("boards/main/board.json", json!([])),
        ] {
            assert_eq!(
                concerns(path, "/at"),
                json!({"board": "main", "refs": refs})
            );
        }
        assert_eq!(scope("blocks/b/nets/n.json#/name"), "b");
        assert_eq!(scope("b#area:2"), "b");
        assert_eq!(scope("erc.json#/severity/x"), "project");
        // Plan 4.D's items: a designator crosses blocks (the project's
        // revision), a name its block's (the project's for rails), what
        // the merge broke its file's.
        assert_eq!(scope("refdes:board/R5"), "project");
        assert_eq!(scope("name:breakout/AUX"), "breakout");
        assert_eq!(scope("name:/GND"), "project");
        assert_eq!(scope("faults:blocks/b/nets/n.json#/class"), "b");
        assert_eq!(scope("faults:erc:0123456789abcdef"), "project");
        assert_eq!(scope("duplicate:buck/0123456789abcdef"), "buck");
        assert_eq!(scope("faults:rails/gnd.json#/name"), "project");
        // Plan 14.C: a board's items and files are its board's.
        for (id, want) in [
            ("board:main/71fe55cf69247988", "board:main"),
            ("board:main#unchecked", "board:main"),
            ("faults:board:main/71fe55cf69247988", "board:main"),
            ("boards/main/tracks/tspare.json#/net", "board:main"),
            ("faults:boards/main/tracks/t.json#/net", "board:main"),
            ("redundant:main/0123456789abcdef", "board:main"),
        ] {
            assert_eq!(scope(id), want, "{id}");
        }
        for k in [
            "refdes_clash",
            "annotate_conflict",
            "name_clash",
            "merge_faults",
            "layout_whole",
            "board_redundant",
            "same_part",
        ] {
            assert!(KINDS.contains(&k), "{k}");
        }
    }

    /// `erc.json` at a severity, as ryueda writes it.
    pub(crate) fn erc(level: &str) -> String {
        format!(
            "{{\n  \"format\": 1,\n  \"kind\": \"ryueda.erc\",\n  \"severity\": {{\n    \"pin_conflict\": \"{level}\"\n  }}\n}}\n"
        )
    }

    /// A design project in a repository, mid-merge: `erc.json` changed on
    /// both sides (`error` ours, `off` theirs, `warning` the base) and,
    /// with no driver in this clone, merged by Git as lines.
    pub(crate) fn erc_conflict(r: &Path) {
        let git = |a: &[&str]| crate::git::tests::git(r, a);
        git(&["init", "-q"]);
        manifest(r, ProjectKind::Design, &[]);
        std::fs::write(r.join("erc.json"), erc("warning")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        git(&["checkout", "-q", "-b", "other"]);
        std::fs::write(r.join("erc.json"), erc("off")).unwrap();
        git(&["commit", "-q", "-a", "-m", "theirs"]);
        git(&["checkout", "-q", "main"]);
        std::fs::write(r.join("erc.json"), erc("error")).unwrap();
        git(&["commit", "-q", "-a", "-m", "ours"]);
        let out = crate::git::tests::git_command()
            .current_dir(r)
            .args(["merge", "-q", "other"])
            .output()
            .unwrap();
        assert!(!out.status.success());
    }

    #[test]
    fn a_text_conflict_and_a_record_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git = |a: &[&str]| crate::git::tests::git(r, a);
        erc_conflict(r);
        let mut s = Session::open(r).unwrap();
        let v = status(&mut s).unwrap();
        assert_eq!(
            (v["already_failing"].clone(), v["warnings"].clone()),
            (json!({"count": 0, "by_code": []}), json!([]))
        );
        // A record is listed, so nothing semantic was judged yet (#1360).
        let held: Vec<(&str, &str)> = v["pending"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["judgement"].as_str().unwrap(),
                    p["until"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            held,
            [
                ("semantic", "records"),
                ("boards", "records"),
                ("pdm", "records"),
                ("layouts", "records")
            ]
        );
        assert_eq!(
            v["next"],
            "settle these 1 item(s); then designators, nets, boards and layouts are judged and more items may follow"
        );
        assert_eq!(
            (v["step"].as_str(), v["clean"].as_bool()),
            (Some("merge"), Some(false))
        );
        let c = &v["conflicts"][0];
        assert_eq!(
            (c["id"].as_str(), c["kind"].as_str()),
            (Some("erc.json#"), Some("merge_unparsed"))
        );
        assert_eq!(c["choices"], json!(["ours", "theirs"]));
        // Asked again with nothing moved: the same answer, kept.
        assert_eq!(status(&mut s).unwrap(), v);
        // A record in the file: listed by pointer, with its sides.
        let rec = json!({"format": 1, "kind": "ryueda.erc", "severity": {"pin_conflict": "error"},
            "conflicts": {"/severity/pin_conflict": {"kind": "value", "base": "warning", "ours": "error", "theirs": "off"}}});
        std::fs::write(r.join("erc.json"), crate::canonical::to_string(&rec)).unwrap();
        s.reload().unwrap();
        let v = status(&mut s).unwrap();
        let ids: Vec<&str> = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["id"].as_str())
            .collect();
        assert_eq!(ids, ["erc.json#/severity/pin_conflict"]);
        assert_eq!(v["conflicts"][0]["theirs"], "off");
        assert_eq!(
            v["conflicts"][0]["choices"],
            json!(["ours", "theirs", "value"])
        );
        // Outside a merge: not_merging.
        git(&["merge", "--abort"]);
        s.reload().unwrap();
        assert_eq!(status(&mut s).unwrap_err().code, Code::NotMerging);
    }

    fn res(conflict: &str, choice: &str) -> crate::proto::Resolution {
        crate::proto::Resolution {
            conflict: conflict.to_owned(),
            choice: choice.to_owned(),
            value: None,
            repair: None,
        }
    }

    fn record(r: &Path) {
        let rec = json!({"format": 1, "kind": "ryueda.erc", "severity": {"pin_conflict": "error"},
            "conflicts": {"/severity/pin_conflict": {"kind": "value", "base": "warning", "ours": "error", "theirs": "off"}}});
        std::fs::write(r.join("erc.json"), crate::canonical::to_string(&rec)).unwrap();
    }

    #[test]
    fn resolutions_settle_records_and_unmerged_paths() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        erc_conflict(r);
        let mut s = Session::open(r).unwrap();
        let none = BTreeMap::new();
        let e = resolve(&mut s, &[res("nope#", "ours")], &none).unwrap_err();
        assert_eq!(e.code, Code::ConflictNotFound);
        // Theirs of a file Git merged as lines: the index's stage 3.
        let v = resolve(&mut s, &[res("erc.json#", "theirs")], &none).unwrap();
        assert_eq!(v["resolved"], json!(["erc.json#"]));
        assert_eq!(
            v["changes"],
            json!([{"path": "erc.json", "change": "written"}])
        );
        assert_eq!(
            std::fs::read_to_string(r.join("erc.json")).unwrap(),
            erc("off")
        );
        assert_eq!(
            (
                v["status"]["clean"].clone(),
                v["status"]["unstaged"].clone()
            ),
            (json!(true), json!(["erc.json"]))
        );
        // A record's entry settled by a value: the record goes with it.
        record(r);
        s.reload().unwrap();
        let mut by_value = res("erc.json#/severity/pin_conflict", "value");
        by_value.value = Some(json!("warning"));
        resolve(&mut s, &[by_value], &none).unwrap();
        assert_eq!(
            std::fs::read_to_string(r.join("erc.json")).unwrap(),
            erc("warning")
        );
        // A choice the item doesn't offer, and a stale project revision.
        record(r);
        s.reload().unwrap();
        let e = resolve(
            &mut s,
            &[res("erc.json#/severity/pin_conflict", "repair")],
            &none,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        let stale = BTreeMap::from([("project".to_owned(), "0".repeat(32))]);
        let e = resolve(
            &mut s,
            &[res("erc.json#/severity/pin_conflict", "ours")],
            &stale,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::Conflict);
        assert_eq!(
            std::fs::read_to_string(r.join("erc.json")).unwrap(),
            crate::canonical::to_string(
                &json!({"format": 1, "kind": "ryueda.erc", "severity": {"pin_conflict": "error"},
            "conflicts": {"/severity/pin_conflict": {"kind": "value", "base": "warning", "ours": "error", "theirs": "off"}}})
            ),
            "refused: nothing written"
        );
    }

    /// ryueda 15.A: a resolution in a dry run is settled and answered,
    /// and nothing reaches the files; the conflict is still there after.
    #[test]
    fn a_dry_resolution_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        erc_conflict(r);
        let mut s = Session::open(r).unwrap();
        let before = crate::session::current(r).unwrap();
        s.begin_dry();
        let v = resolve(&mut s, &[res("erc.json#", "theirs")], &BTreeMap::new()).unwrap();
        s.end_dry();
        assert_eq!(v["resolved"], json!(["erc.json#"]));
        assert_eq!(crate::session::current(r).unwrap(), before);
        let now = status(&mut s).unwrap();
        assert!(
            now["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == "erc.json#"),
            "{now}"
        );
    }

    /// `erc_conflict`'s merge, with a record in `ryueda.json` too: the
    /// project doesn't open.
    fn a_manifest_record(r: &Path) {
        erc_conflict(r);
        let mut m: Value =
            serde_json::from_slice(&std::fs::read(r.join("ryueda.json")).unwrap()).unwrap();
        m["format"] = json!(2);
        m["properties"] = json!({"a": "1"});
        m["conflicts"] =
            json!({"/properties/a": {"kind": "value", "base": "0", "ours": "1", "theirs": "2"}});
        std::fs::write(r.join("ryueda.json"), crate::canonical::to_string(&m)).unwrap();
    }

    #[test]
    fn a_window_says_hello_over_a_manifest_record() {
        use ryu_session::live::{Kind, Live};
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        a_manifest_record(r);
        let mut live = Live::<crate::Eda>::new();
        let job = ryu_session::job::Job::default();
        let mut slot = None;
        let mut ask =
            |req| crate::server::handle_job(&mut slot, Some(&mut live), None, r, req, &job);
        let hello = ask(crate::proto::Request::SessionHello {
            kind: Kind::Human,
            name: Some("Dana".into()),
            participant: None,
        })
        .unwrap()
        .result;
        let me = hello["participant"].as_str().unwrap().to_owned();
        assert!(hello["session"]["participants"].is_array(), "{hello}");
        let list = ask(crate::proto::Request::ParticipantList {})
            .unwrap()
            .result;
        assert!(
            list["participants"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == me.as_str()),
            "{list}"
        );
        // The merge is answered from the files; anything else is refused.
        let v = ask(crate::proto::Request::MergeStatus { full: false })
            .unwrap()
            .result;
        assert_eq!(v["clean"], false, "{v}");
        let scene = crate::proto::Request::from_rpc("scene", Some(json!({}))).unwrap();
        assert_eq!(ask(scene).err().map(|e| e.code), Some(Code::MergeConflict));
        // No live session (in process): hello is refused as before.
        let e = crate::server::handle_job(
            &mut None,
            None,
            None,
            r,
            crate::proto::Request::SessionHello {
                kind: Kind::Human,
                name: None,
                participant: None,
            },
            &job,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::MergeConflict, "{}", e.message);
    }

    #[test]
    fn a_manifest_record_is_settled_without_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        a_manifest_record(r);
        assert_eq!(
            Session::open(r).err().map(|e| e.code),
            Some(Code::MergeConflict)
        );
        let ask = |req| crate::server::handle_safely(&mut None, None, None, r, req);
        let v = ask(crate::proto::Request::MergeStatus { full: false })
            .unwrap()
            .result;
        let ids: Vec<&str> = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["id"].as_str())
            .collect();
        assert_eq!(ids, ["erc.json#", "ryueda.json#/properties/a"]);
        // `--expect` has no revision to guard here: refused, nothing written.
        let before = std::fs::read(r.join("ryueda.json")).unwrap();
        let e = ask(crate::proto::Request::MergeResolve {
            resolutions: vec![res("ryueda.json#/properties/a", "theirs")],
            expected_revisions: BTreeMap::from([("project".to_owned(), "0".repeat(32))]),
        })
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{}", e.message);
        assert_eq!(std::fs::read(r.join("ryueda.json")).unwrap(), before);
        let v = ask(crate::proto::Request::MergeResolve {
            resolutions: vec![res("ryueda.json#/properties/a", "theirs")],
            expected_revisions: BTreeMap::new(),
        })
        .unwrap()
        .result;
        assert_eq!(v["unloaded"], true);
        let p = Project::load(r).unwrap();
        assert_eq!(p.manifest.properties["a"], "2");
    }

    #[test]
    fn what_a_blocks_layout_depends_on() {
        assert!(affects("blocks/b/components/r1.json", "b"));
        assert!(affects("blocks/c/block.json", "b"), "an instance's ports");
        assert!(!affects("blocks/c/components/r1.json", "b"));
        assert!(!affects("blocks/bb/layout.json", "b"));
        assert!(affects("rails/gnd.json", "b") && affects("../lib/library/symbols/r.json", "b"));
        assert!(!affects("erc.json", "b") && affects("style.json", "b"));
        assert!(
            !affects("boards/b/board.json", "b"),
            "boards never move a sheet"
        );
        assert!(!affects("boards/b/placements/r1.json", "b"));
        let f = |pairs: &[(&str, &str)]| -> Files {
            pairs
                .iter()
                .map(|(p, b)| (p.to_string(), std::sync::Arc::from(b.as_bytes())))
                .collect()
        };
        let a = f(&[("blocks/b/layout.json", "1"), ("blocks/c/nets/n.json", "1")]);
        let b = f(&[("blocks/b/layout.json", "1"), ("blocks/c/nets/n.json", "2")]);
        assert!(same(&a, &b, "b") && !same(&a, &b, "c"));
        let rec = json!({"kind": "ryueda.layout", "format": 1,
            "conflicts": {"": {"kind": "layout_pending", "ours": {}, "theirs": {}}}});
        let w = f(&[
            ("blocks/b/layout.json", &crate::canonical::to_string(&rec)),
            ("blocks/c/layout.json", "{}"),
        ]);
        assert_eq!(pending(&w), [crate::id::Id::parse("b", "block").unwrap()]);
    }

    #[test]
    fn an_id_collision_says_what_its_sides_differ_in() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        erc_conflict(r);
        let part = |refdes: &str, net: &str| {
            json!({"kind": "ryueda.component", "format": 1, "of": {"id": "c_100n"},
                   "refdes": refdes, "pins": {"1": net}})
        };
        let mut rec = part("C98", "sda");
        rec["conflicts"] = json!({"": {"kind": "id_collision",
            "ours": part("C98", "sda"), "theirs": part("C97", "scl")}});
        crate::source::write_atomic(
            &r.join("blocks/top/components/tp4.json"),
            crate::canonical::to_string(&rec),
        )
        .unwrap();
        let mut s = Session::open(r).unwrap();
        let v = status(&mut s).unwrap();
        let c = v["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "blocks/top/components/tp4.json#")
            .unwrap()
            .clone();
        assert_eq!(
            c["differs"],
            json!([
                {"at": "/pins/1", "ours": "sda", "theirs": "scl"},
                {"at": "/refdes", "ours": "C98", "theirs": "C97"},
            ]),
            "{c}"
        );
        assert_eq!(
            c["message"],
            "blocks/top/components/tp4.json: each side added something different under this ID (/pins/1, /refdes)"
        );
    }

    #[test]
    fn already_failing_is_grouped_by_code() {
        let fault = |code: &str, path: &str| {
            json!({"code": code, "severity": "error",
            "message": "m", "details": {"path": path, "pointer": "/footprint"}})
        };
        let mut list: Vec<Value> = (1..=5)
            .map(|n| {
                fault(
                    "footprint_missing",
                    &format!("blocks/b/components/c{n}.json"),
                )
            })
            .collect();
        list.push(json!({"id": "71fe55cf69247988", "code": "net_open", "message": "m"}));
        list.push(json!({"code": "board_unchecked", "board": "main", "error": {}}));
        let g = grouped(&list, false);
        assert_eq!(g["count"], 7);
        assert_eq!(g["by_code"][0]["code"], "footprint_missing");
        assert_eq!(g["by_code"][0]["count"], 5);
        assert_eq!(
            g["by_code"][0]["first"],
            json!([
                "blocks/b/components/c1.json#/footprint",
                "blocks/b/components/c2.json#/footprint",
                "blocks/b/components/c3.json#/footprint",
            ])
        );
        assert_eq!(
            g["by_code"][0]["line"],
            "footprint_missing × 5: blocks/b/components/c1.json#/footprint, blocks/b/components/c2.json#/footprint, blocks/b/components/c3.json#/footprint, …"
        );
        // Ties by code: board_unchecked before net_open.
        assert_eq!(g["by_code"][1]["first"], json!(["board:main"]));
        assert_eq!(g["by_code"][2]["first"], json!(["71fe55cf69247988"]));
        assert!(g.get("items").is_none());
        assert_eq!(grouped(&list, true)["items"], json!(list));
        assert_eq!(grouped(&[], false), json!({"count": 0, "by_code": []}));
    }

    #[test]
    fn a_redundant_warning_is_found_by_its_id() {
        let now = json!({"conflicts": [], "warnings": [
            {"code": "erc_floating"},
            {"id": "redundant:main/0123456789abcdef", "kind": "board_redundant"},
        ]});
        assert_eq!(
            find(&now, "redundant:main/0123456789abcdef").unwrap()["kind"],
            "board_redundant"
        );
        assert_eq!(
            find(&now, "redundant:main/x").unwrap_err().code,
            Code::ConflictNotFound
        );
    }
}
