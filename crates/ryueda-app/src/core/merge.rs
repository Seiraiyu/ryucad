//! A merge in progress as the window knows it (design 688, Conflict
//! panel): `merge.status`'s answer, read when the window opens and again
//! whenever the session announces it moved (`merge.changed`), and what the
//! panel's last resolve met. ryueda never stages or commits: once settled,
//! `git add` and the commit are the person's.

use ryu_doc::error::{Code, Error};
use serde_json::Value;

/// The merge as the window knows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merge {
    /// `merge.status`'s answer; `null` when it couldn't be made.
    pub status: Value,
    /// Why there is no status.
    pub error: Option<Error>,
    /// A resolve is on its way.
    pub resolving: bool,
    /// The conflicts the last resolve named, and why it was refused: kept
    /// on their rows until the next resolve.
    pub refused: Option<(Vec<String>, Error)>,
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

impl Merge {
    pub fn of(status: Value) -> Merge {
        Merge {
            status,
            ..Merge::default()
        }
    }

    pub fn broken(e: Error) -> Merge {
        Merge {
            error: Some(e),
            ..Merge::default()
        }
    }

    /// This merge, keeping what the window had in hand: a resolve on its
    /// way and the last refusal.
    pub fn keeping(mut self, old: Option<&Merge>) -> Merge {
        if let Some(old) = old {
            self.resolving = old.resolving;
            self.refused = old.refused.clone();
        }
        self
    }

    /// `merge.status`'s answer: no merge outside one (`not_merging`) or
    /// outside a repository (`not_a_git_repo`).
    pub fn answered(old: Option<&Merge>, a: Result<Value, Error>) -> Option<Merge> {
        match a {
            Ok(v) => Some(Merge::of(v).keeping(old)),
            Err(e) if matches!(e.code, Code::NotMerging | Code::NotAGitRepo) => None,
            Err(e) => Some(Merge::broken(e).keeping(old)),
        }
    }

    /// `merge.changed`'s params.
    pub fn noted(old: Option<&Merge>, params: &Value) -> Option<Merge> {
        if params["merging"] != true {
            return None;
        }
        if let Some(e) = params.get("error") {
            let e = serde_json::from_value(e.clone())
                .unwrap_or_else(|_| Error::new(Code::Internal, e.to_string()));
            return Some(Merge::broken(e).keeping(old));
        }
        Some(Merge::of(params["status"].clone()).keeping(old))
    }

    /// A resolve's answer (its `status`), or its refusal: kept on the
    /// rows it named, the status as it was until it is read again.
    pub fn resolved(
        old: Option<&Merge>,
        ids: Vec<String>,
        a: Result<Value, Error>,
    ) -> Option<Merge> {
        match a {
            Ok(v) => Merge::answered(None, Ok(v["status"].clone())),
            Err(e) if matches!(e.code, Code::NotMerging | Code::NotAGitRepo) => None,
            Err(e) => {
                let mut m = old.cloned().unwrap_or_else(|| Merge::broken(e.clone()));
                m.resolving = false;
                m.refused = Some((ids, e));
                Some(m)
            }
        }
    }

    /// Unsettled items by the block they concern.
    pub fn blocks(&self) -> std::collections::BTreeMap<String, usize> {
        let mut out = std::collections::BTreeMap::new();
        for c in self.conflicts() {
            if let Some(b) = block_of(c) {
                *out.entry(b).or_insert(0) += 1;
            }
        }
        out
    }

    /// Unsettled items by the sheet of `block` they are on: a layout
    /// area's sheets, else the sheets seen drawing its references.
    pub fn sheets(
        &self,
        block: &str,
        nav: &crate::core::nav::Navigator,
    ) -> std::collections::BTreeMap<String, usize> {
        let mut out = std::collections::BTreeMap::new();
        for c in self
            .conflicts()
            .iter()
            .filter(|c| block_of(c).as_deref() == Some(block))
        {
            let mut on: std::collections::BTreeSet<String> =
                owned(&c["concerns"]["sheets"]).into_iter().collect();
            for r in owned(&c["concerns"]["refs"]) {
                on.extend(nav.reach(block, &r));
            }
            for s in on {
                *out.entry(s).or_insert(0) += 1;
            }
        }
        out
    }

    /// What Git is in the middle of: `merge`, `cherry-pick`, `revert` or
    /// `rebase`.
    pub fn step(&self) -> &str {
        self.status["step"].as_str().unwrap_or("merge")
    }

    pub fn conflicts(&self) -> &[Value] {
        self.status["conflicts"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
    }

    pub fn conflict(&self, id: &str) -> Option<&Value> {
        self.conflicts().iter().find(|c| c["id"] == id)
    }

    pub fn clean(&self) -> bool {
        self.error.is_none() && self.status["clean"] == true
    }

    pub fn unstaged(&self) -> Vec<&str> {
        strings(&self.status["unstaged"])
    }

    /// New project files the index doesn't hold at all.
    pub fn untracked(&self) -> Vec<&str> {
        strings(&self.status["untracked"])
    }

    /// What the merge settled that waits for `git add`.
    pub fn settled(&self) -> Vec<&str> {
        let untracked = self.untracked();
        self.unstaged()
            .into_iter()
            .filter(|f| !untracked.contains(f))
            .collect()
    }

    /// Why the last resolve was refused, when it named `id`.
    pub fn refused_for(&self, id: &str) -> Option<&Error> {
        self.refused
            .as_ref()
            .filter(|(ids, _)| ids.iter().any(|x| x == id))
            .map(|(_, e)| e)
    }

    /// The status line's words: `3 to settle · 2 to stage`.
    pub fn summary(&self) -> String {
        if self.error.is_some() {
            return format!("{}: can't tell what is left", self.step());
        }
        let mut parts = Vec::new();
        let (n, s) = (self.conflicts().len(), self.settled().len());
        if n > 0 {
            parts.push(format!("{n} to settle"));
        }
        if s > 0 {
            parts.push(format!("{s} to stage"));
        }
        if parts.is_empty() {
            "settled: ready to commit".to_owned()
        } else {
            parts.join(" · ")
        }
    }
}
/// One thing a row offers: a side taken, or a planned repair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub label: String,
    /// `ours`, `theirs` or `repair`, as `merge.resolve` takes it.
    pub choice: String,
    pub repair: Option<String>,
    pub recommended: bool,
    /// What it will write, from the status's plan: its summary first.
    pub plan: Vec<String>,
}

/// One item of `merge.status`, as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub message: String,
    pub cause: String,
    pub files: Vec<String>,
    pub refs: Vec<String>,
    /// The block it concerns, or its references' one block.
    pub block: Option<String>,
    /// The board it concerns (plan 14.C): its Show is on the board tile.
    pub board: Option<String>,
    /// A layout area's sheets.
    pub sheets: Vec<String>,
    /// `(side, shortened, in full)` for base, ours and theirs.
    pub values: Vec<(&'static str, String, String)>,
    pub actions: Vec<Action>,
    /// The CLI's line for a value of one's own, when one is taken.
    pub typed: Option<String>,
    /// What a person does when no action here settles it.
    pub hint: Option<String>,
    /// A layout area's fellow areas, itself included: settled together.
    pub with: Vec<String>,
}

impl Row {
    /// Whether Show has something to show.
    pub fn showable(&self) -> bool {
        !self.refs.is_empty() || self.block.is_some() || self.board.is_some()
    }
}

fn owned(v: &Value) -> Vec<String> {
    strings(v).into_iter().map(str::to_owned).collect()
}

/// A value as a row shows it: text bare, else its JSON, cut at 40
/// characters; and in full.
pub fn short(v: &Value) -> (String, String) {
    let full = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let short = if full.chars().count() > 40 {
        format!("{}…", full.chars().take(39).collect::<String>())
    } else {
        full.clone()
    };
    (short, full)
}

/// A board object's place, `at`, in millimetres as commands take it: its
/// file holds nanometres.
fn placed_at(c: &Value, v: &Value) -> Option<String> {
    if !c["concerns"]["board"].is_string() || c["pointer"] != "/at" {
        return None;
    }
    let [x, y] = v.as_array()?.as_slice() else {
        return None;
    };
    let mm = |v: &Value| v.as_i64().map(|n| n as f64 / 1e6);
    Some(format!("{}, {} mm", mm(x)?, mm(y)?))
}

/// The block an item concerns: its own, or its references' when they
/// share one.
fn block_of(c: &Value) -> Option<String> {
    if let Some(b) = c["concerns"]["block"].as_str() {
        return Some(b.to_owned());
    }
    // A board's references (`<board>:…`) are no block's.
    if c["concerns"]["board"].is_string() {
        return None;
    }
    let refs = owned(&c["concerns"]["refs"]);
    let first = refs.first()?.split('/').next()?.to_owned();
    refs.iter()
        .all(|r| r.split('/').next() == Some(first.as_str()))
        .then_some(first)
}

fn label(repair: &str) -> String {
    match repair {
        "relayout" => "Relay out".to_owned(),
        "merge" => "Merge layouts".to_owned(),
        "keep_ours" => "Keep ours".to_owned(),
        "keep_theirs" => "Keep theirs".to_owned(),
        "keep_both" => "Keep both".to_owned(),
        "drop_ours" => "Drop ours".to_owned(),
        "drop_theirs" => "Drop theirs".to_owned(),
        "same_part" => "Same part".to_owned(),
        other => {
            let mut c = other.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }
    }
}

/// What a repair will write, from the status's plan: its summary, then a
/// line per change it names.
fn plan(c: &Value, r: &Value) -> Vec<String> {
    let mut out: Vec<String> = r["summary"]
        .as_str()
        .map(str::to_owned)
        .into_iter()
        .collect();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    match r["id"].as_str().unwrap_or_default() {
        "renumber" | "annotate" => {
            for x in r["changes"].as_array().into_iter().flatten() {
                let (comp, to) = (text(&x["component"]), text(&x["refdes"]));
                out.push(match c["refdes"].as_str() {
                    Some(from) => format!("{comp}: {from} → {to}"),
                    None => format!("{comp} → {to}"),
                });
            }
        }
        "join" => out.push(format!(
            "theirs' {} joins ours' {}",
            text(&r["net"]),
            text(&r["into"])
        )),
        "rename" => {
            for x in r["renames"].as_array().into_iter().flatten() {
                out.push(format!("theirs' {} → {}", text(&c["name"]), text(&x["to"])));
            }
        }
        "restore" => {
            for f in owned(&r["files"]) {
                out.push(format!("brings back {f}"));
            }
        }
        // Board repairs (plan 14.C): each file written, as the status planned.
        "keep_ours" | "keep_theirs" | "unplace" | "drop_ours" | "drop_theirs" => {
            for w in r["writes"].as_array().into_iter().flatten() {
                // A same_part repair's users name the kept ID (#1616).
                let verb = match w["change"].as_str() {
                    Some("restored") => "restores",
                    Some("changed") => "rewrites",
                    _ => "removes",
                };
                out.push(format!("{verb} {}", text(&w["path"])));
            }
        }
        // Theirs' object under its new ID (ryueda 22.A).
        "keep_both" => {
            let old = c["files"][0]
                .as_str()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or_default()
                .trim_end_matches(".json")
                .to_owned();
            out.push(format!("theirs' {old} → {}", text(&r["to"])));
        }
        "remove" => {
            for f in owned(&r["files"]) {
                out.push(format!("removes {f}"));
            }
        }
        "relayout" if c["kind"] == "layout_conflict" => {
            if let Some((b, n)) = c["id"].as_str().and_then(|i| i.split_once("#area:")) {
                out.push(format!("relays out area {n} of {b}"));
            }
        }
        _ => {}
    }
    // What the board would still find after it (plan 14.C).
    for l in r["leaves"].as_array().into_iter().flatten() {
        out.push(format!("still finds: {}", text(&l["message"])));
    }
    out
}

fn row(c: &Value) -> Row {
    let id = c["id"].as_str().unwrap_or_default().to_owned();
    let kind = c["kind"].as_str().unwrap_or("conflict").to_owned();
    let files = owned(&c["files"]);
    let block = block_of(c);
    let board = c["concerns"]["board"].as_str().map(str::to_owned);
    // A board's item is named by what it is on it, `main:R1` (#2159).
    let on_board = board.clone().map(|b| {
        let refs = owned(&c["concerns"]["refs"]);
        match refs.as_slice() {
            [one] => one.clone(),
            _ => format!("board {b}"),
        }
    });
    let at = on_board
        .or_else(|| block.clone())
        .or_else(|| files.first().cloned())
        .unwrap_or_else(|| id.clone());
    let choices = owned(&c["choices"]);
    let mut actions = Vec::new();
    for (side, text) in [("ours", "Take ours"), ("theirs", "Take theirs")] {
        if choices.iter().any(|x| x == side) {
            actions.push(Action {
                label: text.to_owned(),
                choice: side.to_owned(),
                repair: None,
                recommended: false,
                plan: Vec::new(),
            });
        }
    }
    for (i, r) in c["repairs"].as_array().into_iter().flatten().enumerate() {
        let Some(rid) = r["id"].as_str() else {
            continue;
        };
        actions.push(Action {
            label: label(rid),
            choice: "repair".to_owned(),
            repair: Some(rid.to_owned()),
            recommended: i == 0,
            plan: plan(c, r),
        });
    }
    let values = ["base", "ours", "theirs"]
        .into_iter()
        .filter_map(|k| c.get(k).map(|v| (k, v)))
        .map(|(k, v)| match placed_at(c, v) {
            Some(mm) => (k, (mm, short(v).1)),
            None => (k, short(v)),
        })
        .map(|(k, (s, f))| (k, s, f))
        .collect();
    let typed = choices
        .iter()
        .any(|x| x == "value")
        .then(|| format!("ryueda merge resolve '{id}' --value '<JSON>'"));
    let hint = match kind.as_str() {
        "merge_faults" => Some(
            "Fixed by editing: Show takes you there, and the status is read again as the files change."
                .to_owned(),
        ),
        "annotate_conflict" => Some(
            "Unlock all but one of them (`ryueda component edit <component> --unlock`); the status is read again."
                .to_owned(),
        ),
        "board_unchecked" => Some(
            "The merged board can't be checked: fix what its error names (Show opens the board); the status is read again."
                .to_owned(),
        ),
        "component_redundant" => Some(
            "A warning: it never blocks the commit. Drop one side's copy of the part (its placements and tracks go with it), or keep both."
                .to_owned(),
        ),
        "same_part" => Some(
            "A warning: it never blocks the commit. Both sides made this library component under their own IDs: keep one, and the other's users name it."
                .to_owned(),
        ),
        "board_redundant" => Some(
            "A warning: it never blocks the commit. Drop one side's copper, or leave both."
                .to_owned(),
        ),
        "pdm_broke" if actions.is_empty() => Some(
            "Set the property with `ryueda props set`; the status is read again.".to_owned(),
        ),
        _ => None,
    };
    // What an ID collision's sides differ in (#1361), the first three.
    let mut message = c["message"].as_str().unwrap_or_default().to_owned();
    for d in c["differs"].as_array().into_iter().flatten().take(3) {
        let (o, _) = short(&d["ours"]);
        let (t, _) = short(&d["theirs"]);
        message.push_str(&format!(
            "\n{}: {o} ↔ {t}",
            d["at"].as_str().unwrap_or_default()
        ));
    }
    Row {
        title: format!("{kind} in {at}"),
        message,
        cause: c["cause"].as_str().unwrap_or_default().to_owned(),
        refs: owned(&c["concerns"]["refs"]),
        sheets: owned(&c["concerns"]["sheets"]),
        with: owned(&c["with"]),
        id,
        kind,
        files,
        block,
        board,
        values,
        actions,
        typed,
        hint,
    }
}

/// Every item of a status, in its order.
pub fn rows(status: &Value) -> Vec<Row> {
    // Duplicate board work is a warning, settled like an item (#1362).
    let redundant = status["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| {
            matches!(
                w["kind"].as_str(),
                Some("board_redundant" | "component_redundant" | "same_part")
            )
        });
    status["conflicts"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(redundant)
        .map(row)
        .collect()
}

/// What an area of a block's layout takes in its group's Apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    #[default]
    Relayout,
    Ours,
    Theirs,
}

impl Pick {
    fn resolution(self) -> (String, Option<String>) {
        match self {
            Pick::Relayout => ("repair".to_owned(), Some("relayout".to_owned())),
            Pick::Ours => ("ours".to_owned(), None),
            Pick::Theirs => ("theirs".to_owned(), None),
        }
    }
}

/// A block's layout areas, settled together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub block: String,
    pub areas: Vec<Row>,
}

/// What one resolve settles: each conflict's ID, choice and repair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    pub items: Vec<(String, String, Option<String>)>,
}

impl Batch {
    /// A row's action; a layout area's takes every area of its block.
    pub fn one(r: &Row, a: &Action) -> Batch {
        // A whole layout names its areas but settles alone (ryueda 22.A).
        let ids = if r.with.is_empty() || r.kind == "layout_whole" {
            vec![r.id.clone()]
        } else {
            r.with.clone()
        };
        Batch {
            items: ids
                .into_iter()
                .map(|id| (id, a.choice.clone(), a.repair.clone()))
                .collect(),
        }
    }

    /// Relay out every area of a block.
    pub fn relayout_all(g: &Group) -> Batch {
        Batch::areas(g, &std::collections::BTreeMap::new())
    }

    /// Each area as picked (relaid out unless picked otherwise).
    pub fn areas(g: &Group, picks: &std::collections::BTreeMap<String, Pick>) -> Batch {
        Batch {
            items: g
                .areas
                .iter()
                .map(|r| {
                    let (choice, repair) =
                        picks.get(&r.id).copied().unwrap_or_default().resolution();
                    (r.id.clone(), choice, repair)
                })
                .collect(),
        }
    }

    pub fn ids(&self) -> Vec<String> {
        self.items.iter().map(|(id, ..)| id.clone()).collect()
    }
}

/// The rows but layout areas, and the areas by block, in the status's
/// order.
pub fn groups(rows: Vec<Row>) -> (Vec<Row>, Vec<Group>) {
    let mut singles = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    for r in rows {
        if r.kind != "layout_conflict" {
            singles.push(r);
            continue;
        }
        let block = r
            .block
            .clone()
            .unwrap_or_else(|| r.id.split('#').next().unwrap_or_default().to_owned());
        match groups.iter_mut().find(|g| g.block == block) {
            Some(g) => g.areas.push(r),
            None => groups.push(Group {
                block,
                areas: vec![r],
            }),
        }
    }
    (singles, groups)
}

/// An object's string members, by key.
fn strings_of(v: &Value) -> std::collections::BTreeMap<String, String> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .collect()
}

/// The revisions `--expect` names, as `project.info` last gave them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Revisions {
    pub project: Option<String>,
    pub blocks: std::collections::BTreeMap<String, String>,
    /// Each board's (plan 14.C).
    pub boards: std::collections::BTreeMap<String, String>,
}

impl Revisions {
    pub fn read(info: &Value) -> Revisions {
        Revisions {
            project: info["revision"].as_str().map(str::to_owned),
            blocks: strings_of(&info["blocks"]),
            boards: strings_of(&info["boards"]),
        }
    }

    /// A scope's revision: `project`, a board's (`board:<b>`), or a
    /// block's.
    pub fn of(&self, scope: &str) -> Option<&str> {
        if scope == "project" {
            self.project.as_deref()
        } else if let Some(b) = scope.strip_prefix("board:") {
            self.boards.get(b).map(String::as_str)
        } else {
            self.blocks.get(scope).map(String::as_str)
        }
    }
}

/// The `merge.resolve` a batch sends: guarded by every scope it touches
/// that the window knows a revision of, or by nothing while `unloaded`.
pub fn resolution(b: &Batch, revs: &Revisions, unloaded: bool) -> ryueda::proto::Request {
    let mut expected_revisions = std::collections::BTreeMap::new();
    if !unloaded {
        for (id, ..) in &b.items {
            let scope = ryueda::validate::scope(id);
            if let Some(r) = revs.of(&scope) {
                expected_revisions.insert(scope, r.to_owned());
            }
        }
    }
    ryueda::proto::Request::MergeResolve {
        resolutions: b
            .items
            .iter()
            .map(|(id, choice, repair)| ryueda::proto::Resolution {
                conflict: id.clone(),
                choice: choice.clone(),
                value: None,
                repair: repair.clone(),
            })
            .collect(),
        expected_revisions,
    }
}

/// A side of the merge shown read only (Show ours, Show theirs): the
/// sheet as that side's commit draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peek {
    /// `ours` or `theirs`.
    pub side: String,
    pub commit: String,
}

impl Merge {
    /// `ours` or `theirs` at the merge's commit.
    pub fn side(&self, side: &str) -> Option<Peek> {
        if !matches!(side, "ours" | "theirs") {
            return None;
        }
        let commit = self.status[side]["commit"].as_str()?;
        Some(Peek {
            side: side.to_owned(),
            commit: commit.to_owned(),
        })
    }
}

/// A scene's params with a side shown: `rev` at its commit, and no
/// compare.
pub fn peeked(mut p: Value, peek: Option<&Peek>) -> Value {
    if let Some(k) = peek {
        if let Some(o) = p.as_object_mut() {
            o.remove("compare");
        }
        p["rev"] = serde_json::json!(k.commit);
    }
    p
}

/// Whether a refusal is the project not opening because `ryueda.json`
/// holds a merge's conflict record.
pub fn manifest_record(e: &Error) -> bool {
    e.code == Code::MergeConflict
        && e.details.get("path").and_then(Value::as_str) == Some(ryueda::project::MANIFEST)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ryu_doc::error::Code;
    use serde_json::json;

    /// #2159: a moved part's row names it and its board, reads in
    /// millimetres, and has something to show.
    #[test]
    fn a_placements_row_names_its_part_in_millimetres() {
        let r = rows(&json!({"conflicts": [{
            "id": "boards/four/placements/a.r1.json#/at", "kind": "value", "cause": "both",
            "message": "m", "files": ["boards/four/placements/a.r1.json"], "pointer": "/at",
            "ours": [2_800_000, 3_000_000], "theirs": [3_200_000, 3_000_000],
            "choices": ["ours", "theirs"], "repairs": [],
            "concerns": {"board": "four", "refs": ["four:R1_A"]}}]}))
        .remove(0);
        assert_eq!(r.title, "value in four:R1_A");
        assert_eq!(r.board.as_deref(), Some("four"));
        assert!(r.showable());
        let short: Vec<&str> = r.values.iter().map(|v| v.1.as_str()).collect();
        assert_eq!(short, ["2.8, 3 mm", "3.2, 3 mm"]);
        assert_eq!(r.values[0].2, "[2800000,3000000]");
    }

    #[test]
    fn a_board_clash_row_names_its_board_and_plans_its_writes() {
        let c = json!({
            "id": "board:main/71fe55cf69247988", "kind": "board_clash", "cause": "both",
            "message": "board main: too close", "files": ["boards/main/tracks/tscl.json"],
            "concerns": {"board": "main", "refs": ["main:track/tscl", "main:track/tsda"]},
            "choices": [],
            "repairs": [
                {"id": "keep_ours", "summary": "keep ours' board", "leaves": [],
                 "writes": [{"path": "boards/main/tracks/tscl.json", "change": "removed"}]},
                {"id": "keep_theirs", "summary": "keep theirs' board",
                 "leaves": [{"id": "x", "code": "drc_clearance", "message": "still too close"}],
                 "writes": [{"path": "boards/main/tracks/tsda.json", "change": "restored"}]}
            ]
        });
        let r = row(&c);
        assert_eq!(r.board.as_deref(), Some("main"));
        assert_eq!(r.block, None, "a board's refs aren't a block's");
        assert!(r.showable());
        assert_eq!(r.actions[0].label, "Keep ours");
        assert_eq!(
            r.actions[0].plan,
            ["keep ours' board", "removes boards/main/tracks/tscl.json"]
        );
        assert_eq!(
            r.actions[1].plan,
            [
                "keep theirs' board",
                "restores boards/main/tracks/tsda.json",
                "still finds: still too close"
            ]
        );
        let revs =
            Revisions::read(&json!({"revision": "p", "blocks": {}, "boards": {"main": "b1"}}));
        assert_eq!(revs.of("board:main"), Some("b1"));
        assert_eq!(revs.of("project"), Some("p"));
    }

    /// A status with one item of every kind the panel shows, in the
    /// daemon's shapes (`validate.rs`, `clash.rs`).
    pub(crate) fn status() -> Value {
        json!({
            "step": "merge",
            "ours": {"commit": "a".repeat(40)}, "theirs": {"commit": "b".repeat(40)},
            "base": {"commit": "c".repeat(40)},
            "clean": false,
            "conflicts": [
                {"id": "blocks/breakout/components/r1.json#/value", "kind": "value",
                 "files": ["blocks/breakout/components/r1.json"],
                 "concerns": {"block": "breakout", "refs": ["breakout/r1"]}, "cause": "both",
                 "message": "blocks/breakout/components/r1.json at /value: changed differently on each side",
                 "pointer": "/value", "base": "4k7", "ours": "10k", "theirs": "47k",
                 "choices": ["ours", "theirs", "value"], "repairs": []},
                {"id": "breakout#area:1", "kind": "layout_conflict", "files": ["blocks/breakout/layout.json"],
                 "concerns": {"block": "breakout", "sheets": ["s1"], "refs": ["breakout/c97", "breakout/c98"]},
                 "cause": "both", "message": "both sides changed this area", "with": ["breakout#area:1", "breakout#area:2"],
                 "choices": ["ours", "theirs"], "repairs": [{"id": "relayout", "summary": "lay this area out again"}]},
                {"id": "breakout#area:2", "kind": "layout_conflict", "files": ["blocks/breakout/layout.json"],
                 "concerns": {"block": "breakout", "sheets": ["s2"], "refs": []},
                 "cause": "both", "message": "both sides changed this area", "with": ["breakout#area:1", "breakout#area:2"],
                 "choices": ["ours", "theirs"], "repairs": [{"id": "relayout", "summary": "lay this area out again"}]},
                {"id": "faults:erc:e1", "kind": "merge_faults", "files": ["blocks/breakout/components/u1.json"],
                 "concerns": {"design": "board", "refs": ["breakout/u1"]}, "cause": "theirs",
                 "message": "ERC finds what neither side had: pin conflict", "choices": [], "repairs": []},
                {"id": "name:breakout/AUX", "kind": "name_clash", "files": ["blocks/breakout/nets/aux_o.json", "blocks/breakout/nets/aux_t.json"],
                 "concerns": {"block": "breakout", "refs": ["breakout/aux_o", "breakout/aux_t"]}, "cause": "both",
                 "message": "breakout/aux_o, breakout/aux_t take the name AUX", "name": "AUX", "choices": [],
                 "repairs": [{"id": "join", "net": "breakout/aux_t", "into": "aux_o", "summary": "theirs' net joins ours'"},
                             {"id": "rename", "renames": [{"path": "blocks/breakout/nets/aux_t.json", "pointer": "/name", "to": "AUX_2"}],
                              "summary": "theirs' take the next free name"}]},
                {"id": "refdes:board/R5", "kind": "refdes_clash", "files": ["blocks/breakout/components/r8.json", "blocks/breakout/components/r9.json"],
                 "concerns": {"design": "board", "refs": ["breakout/r8", "breakout/r9"]}, "cause": "both",
                 "message": "2 occurrences share R5 in the merge", "refdes": "R5", "choices": [],
                 "repairs": [{"id": "renumber", "changes": [{"component": "breakout/r9", "refdes": "R6"}],
                              "summary": "give theirs the next free designators"},
                             {"id": "annotate", "changes": [{"component": "breakout/r8", "refdes": "R5"}, {"component": "breakout/r9", "refdes": "R6"}],
                              "summary": "annotate them in canvas order"}]}
            ],
            "already_failing": {"count": 1, "by_code": [{"code": "erc_floating", "count": 1,
                "first": ["0123456789abcdef"], "line": "erc_floating × 1: 0123456789abcdef"}]},
            "warnings": [],
            "unstaged": ["blocks/breakout/nets/sda.json", "blocks/breakout/new.json"],
            "untracked": ["blocks/breakout/new.json"]
        })
    }

    #[test]
    fn a_status_read_and_summed_up() {
        let m = Merge::of(status());
        assert_eq!(m.step(), "merge");
        assert_eq!(m.conflicts().len(), 6);
        assert!(!m.clean());
        assert_eq!(m.settled(), ["blocks/breakout/nets/sda.json"]);
        assert_eq!(m.untracked(), ["blocks/breakout/new.json"]);
        assert_eq!(m.summary(), "6 to settle · 1 to stage");
        assert!(m.conflict("refdes:board/R5").is_some());
        let mut done = status();
        done["conflicts"] = json!([]);
        done["clean"] = json!(true);
        done["unstaged"] = json!([]);
        done["untracked"] = json!([]);
        assert_eq!(Merge::of(done).summary(), "settled: ready to commit");
        let broken = Merge::broken(Error::new(Code::Internal, "x"));
        assert_eq!(broken.summary(), "merge: can't tell what is left");
    }

    #[test]
    fn answers_and_notes_start_keep_and_end_a_merge() {
        let none = Merge::answered(None, Err(Error::new(Code::NotMerging, "no")));
        assert_eq!(none, None);
        let none = Merge::answered(None, Err(Error::new(Code::NotAGitRepo, "no")));
        assert_eq!(none, None);
        let mut m = Merge::answered(None, Ok(status())).unwrap();
        m.resolving = true;
        m.refused = Some((
            vec!["refdes:board/R5".into()],
            Error::new(Code::Conflict, "moved"),
        ));
        // A status the session publishes keeps what the window had.
        let kept = Merge::noted(Some(&m), &json!({"merging": true, "status": status()})).unwrap();
        assert!(kept.resolving);
        assert_eq!(
            kept.refused_for("refdes:board/R5").unwrap().code,
            Code::Conflict
        );
        assert!(kept.refused_for("name:breakout/AUX").is_none());
        let e = Merge::noted(
            Some(&m),
            &json!({"merging": true, "error": {"code": "internal", "message": "x"}}),
        )
        .unwrap();
        assert_eq!(e.error.unwrap().code, Code::Internal);
        assert_eq!(Merge::noted(Some(&m), &json!({"merging": false})), None);
        let other = Merge::answered(Some(&m), Err(Error::new(Code::Internal, "x"))).unwrap();
        assert!(other.error.is_some() && other.resolving);
    }

    #[test]
    fn every_kind_becomes_a_row_with_its_actions_in_order() {
        let rows = rows(&status());
        let by = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
        let v = by("blocks/breakout/components/r1.json#/value");
        assert_eq!(v.title, "value in breakout");
        assert_eq!(v.refs, ["breakout/r1"]);
        assert_eq!(
            v.values,
            [
                ("base", "4k7".to_owned(), "4k7".to_owned()),
                ("ours", "10k".to_owned(), "10k".to_owned()),
                ("theirs", "47k".to_owned(), "47k".to_owned()),
            ]
        );
        let labels: Vec<&str> = v.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Take ours", "Take theirs"]);
        assert!(v.actions.iter().all(|a| !a.recommended));
        assert_eq!(
            v.typed.as_deref(),
            Some(
                "ryueda merge resolve 'blocks/breakout/components/r1.json#/value' --value '<JSON>'"
            )
        );
        let r = by("refdes:board/R5");
        assert_eq!(r.title, "refdes_clash in breakout", "refs' one block");
        let labels: Vec<(&str, bool)> = r
            .actions
            .iter()
            .map(|a| (a.label.as_str(), a.recommended))
            .collect();
        assert_eq!(labels, [("Renumber", true), ("Annotate", false)]);
        assert_eq!(
            r.actions[0].plan,
            [
                "give theirs the next free designators",
                "breakout/r9: R5 → R6"
            ]
        );
        assert_eq!(
            (r.actions[0].choice.as_str(), r.actions[0].repair.as_deref()),
            ("repair", Some("renumber"))
        );
        let n = by("name:breakout/AUX");
        assert_eq!(
            n.actions[0].plan[1],
            "theirs' breakout/aux_t joins ours' aux_o"
        );
        assert_eq!(n.actions[1].plan[1], "theirs' AUX → AUX_2");
        let a = by("breakout#area:2");
        assert_eq!(a.sheets, ["s2"]);
        assert_eq!(a.with, ["breakout#area:1", "breakout#area:2"]);
        let labels: Vec<&str> = a.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Take ours", "Take theirs", "Relay out"]);
        assert_eq!(a.actions[2].plan[1], "relays out area 2 of breakout");
        let f = by("faults:erc:e1");
        assert!(f.actions.is_empty() && f.typed.is_none());
        assert!(f.hint.as_deref().unwrap().starts_with("Fixed by editing"));
        assert!(f.showable(), "its references");
        assert_eq!(f.block.as_deref(), Some("breakout"));
        let long = short(&json!({"a": "x".repeat(80)}));
        assert_eq!(long.0.chars().count(), 40);
        assert!(long.0.ends_with('…') && long.1.len() > 80);
    }

    #[test]
    fn a_blocks_areas_are_one_group_and_one_batch() {
        let (singles, groups) = groups(rows(&status()));
        assert_eq!(singles.len(), 4);
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.block, "breakout");
        assert_eq!(g.areas.len(), 2);
        let all = Batch::relayout_all(g);
        assert_eq!(
            all.items,
            [
                (
                    "breakout#area:1".to_owned(),
                    "repair".to_owned(),
                    Some("relayout".to_owned())
                ),
                (
                    "breakout#area:2".to_owned(),
                    "repair".to_owned(),
                    Some("relayout".to_owned())
                ),
            ]
        );
        let mut picks = std::collections::BTreeMap::new();
        picks.insert("breakout#area:2".to_owned(), Pick::Theirs);
        let mixed = Batch::areas(g, &picks);
        assert_eq!(
            mixed.items[0].2.as_deref(),
            Some("relayout"),
            "relay out unless picked"
        );
        assert_eq!(
            (mixed.items[1].1.as_str(), mixed.items[1].2.as_deref()),
            ("theirs", None)
        );
        // One area's action takes its block's every area.
        let a = &g.areas[0];
        let ours = Batch::one(a, &a.actions[0]);
        assert_eq!(ours.ids(), ["breakout#area:1", "breakout#area:2"]);
        assert!(ours.items.iter().all(|i| i.1 == "ours"));
        let r = singles.iter().find(|r| r.id == "refdes:board/R5").unwrap();
        let b = Batch::one(r, &r.actions[0]);
        assert_eq!(
            b.items,
            [(
                "refdes:board/R5".to_owned(),
                "repair".to_owned(),
                Some("renumber".to_owned())
            )]
        );
    }

    #[test]
    fn a_resolve_is_guarded_by_each_scope_it_touches() {
        let revs = Revisions::read(
            &json!({"revision": "p1", "blocks": {"breakout": "b1", "sensor": "b2"}}),
        );
        assert_eq!(revs.of("project"), Some("p1"));
        assert_eq!(revs.of("breakout"), Some("b1"));
        assert_eq!(revs.of("gone"), None);
        let b = Batch {
            items: vec![
                (
                    "refdes:board/R5".into(),
                    "repair".into(),
                    Some("renumber".into()),
                ),
                (
                    "blocks/breakout/components/r1.json#/value".into(),
                    "theirs".into(),
                    None,
                ),
                ("gone#area:1".into(), "ours".into(), None),
            ],
        };
        let ryueda::proto::Request::MergeResolve {
            resolutions,
            expected_revisions,
        } = resolution(&b, &revs, false)
        else {
            panic!("merge.resolve")
        };
        assert_eq!(resolutions.len(), 3);
        assert_eq!(resolutions[0].repair.as_deref(), Some("renumber"));
        assert_eq!(resolutions[1].choice, "theirs");
        assert_eq!(
            expected_revisions.into_iter().collect::<Vec<_>>(),
            [
                ("breakout".to_owned(), "b1".to_owned()),
                ("project".to_owned(), "p1".to_owned())
            ],
            "a block it doesn't know isn't guarded"
        );
        let ryueda::proto::Request::MergeResolve {
            expected_revisions, ..
        } = resolution(&b, &revs, true)
        else {
            panic!("merge.resolve")
        };
        assert!(expected_revisions.is_empty(), "unloaded: nothing to guard");
    }

    #[test]
    fn a_resolves_answer_settles_or_keeps_its_refusal() {
        let mut m = Merge::of(status());
        m.resolving = true;
        let ids = vec!["refdes:board/R5".to_owned()];
        let mut after = status();
        after["conflicts"]
            .as_array_mut()
            .unwrap()
            .retain(|c| c["id"] != "refdes:board/R5");
        let done = Merge::resolved(
            Some(&m),
            ids.clone(),
            Ok(json!({"resolved": ids, "status": after})),
        )
        .unwrap();
        assert!(!done.resolving && done.refused.is_none());
        assert!(done.conflict("refdes:board/R5").is_none());
        let refused = Merge::resolved(
            Some(&m),
            ids.clone(),
            Err(Error::new(Code::Conflict, "moved")),
        )
        .unwrap();
        assert!(!refused.resolving);
        assert_eq!(
            refused.refused_for("refdes:board/R5").unwrap().code,
            Code::Conflict
        );
        assert_eq!(
            refused.conflicts().len(),
            6,
            "the status as it was until read again"
        );
        // The merge committed meanwhile: none.
        assert_eq!(
            Merge::resolved(None, ids, Err(Error::new(Code::NotMerging, "no"))),
            None
        );
    }

    #[test]
    fn a_side_is_its_commit_asked_read_only() {
        let m = Merge::of(status());
        let theirs = m.side("theirs").unwrap();
        assert_eq!((theirs.side.as_str(), theirs.commit.len()), ("theirs", 40));
        assert!(m.side("base").is_none(), "only ours and theirs are shown");
        let p = json!({"theme": "light", "block": "breakout", "compare": "HEAD"});
        let q = peeked(p.clone(), Some(&theirs));
        assert_eq!(q["rev"], json!("b".repeat(40)));
        assert!(q.get("compare").is_none(), "a side is drawn plain");
        assert_eq!(peeked(p.clone(), None), p);
    }

    #[test]
    fn blocks_and_sheets_count_their_unsettled_items() {
        let mut nav = crate::core::nav::Navigator::default();
        let sc = crate::core::scene::Scene::from_json(&crate::core::scene::tests::small()).unwrap();
        nav.scene(&sc);
        let m = Merge::of(json!({"conflicts": [
            {"id": "blocks/top/components/r1.json#/value", "kind": "value",
             "concerns": {"block": "top", "refs": ["top/r1"]}},
            {"id": "top#area:1", "kind": "layout_conflict",
             "concerns": {"block": "top", "sheets": ["s2"], "refs": []}},
            {"id": "refdes:d/R1", "kind": "refdes_clash",
             "concerns": {"design": "d", "refs": ["top/r1", "top/r9"]}},
            {"id": "erc.json#", "kind": "modify_delete", "concerns": {"refs": []}}
        ]}));
        assert_eq!(
            m.blocks().into_iter().collect::<Vec<_>>(),
            [("top".to_owned(), 3)]
        );
        assert_eq!(
            m.sheets("top", &nav).into_iter().collect::<Vec<_>>(),
            [("s1".to_owned(), 2), ("s2".to_owned(), 1)]
        );
        assert!(m.sheets("other", &nav).is_empty());
    }

    #[test]
    fn only_the_manifests_record_unloads_the_window() {
        let at = |path: &str| Error::new(Code::MergeConflict, "record").with("path", path);
        assert!(manifest_record(&at("ryueda.json")));
        assert!(!manifest_record(&at("blocks/breakout/layout.json")));
        assert!(!manifest_record(
            &Error::new(Code::NotFound, "x").with("path", "ryueda.json")
        ));
    }

    #[test]
    fn a_whole_layout_batches_alone_and_keep_both_says_what_it_writes() {
        let whole = json!({"id": "b#layout", "kind": "layout_whole", "files": ["blocks/b/layout.json"],
            "concerns": {"block": "b", "refs": []}, "cause": "both", "message": "m",
            "choices": ["ours", "theirs"], "repairs": [], "with": ["b#area:1", "b#area:2"]});
        let r = row(&whole);
        let b = Batch::one(&r, &r.actions[0]);
        assert_eq!(b.ids(), ["b#layout"]);
        let (singles, groups) = groups(vec![r]);
        assert_eq!((singles.len(), groups.len()), (1, 0));
        let c = json!({"id": "blocks/b/components/tp4.json#", "kind": "id_collision",
            "files": ["blocks/b/components/tp4.json"], "concerns": {"block": "b", "refs": ["b/tp4"]},
            "cause": "both", "message": "m", "choices": ["ours", "theirs", "value"],
            "differs": [{"at": "/refdes", "ours": "C98", "theirs": "C97"}],
            "repairs": [{"id": "keep_both", "to": "tp4-2", "summary": "keep ours' object as it is and write theirs' under tp4-2"}]});
        let r = row(&c);
        let keep = r
            .actions
            .iter()
            .find(|a| a.repair.as_deref() == Some("keep_both"))
            .unwrap();
        assert_eq!(keep.label, "Keep both");
        assert!(
            keep.plan.iter().any(|l| l == "theirs' tp4 → tp4-2"),
            "{:?}",
            keep.plan
        );
        assert!(r.message.contains("/refdes: C98 ↔ C97"), "{}", r.message);
    }

    #[test]
    fn a_redundant_warning_is_a_row_with_its_drops() {
        let mut s = status();
        s["warnings"] = json!([{"id": "redundant:main/0123456789abcdef", "kind": "board_redundant",
            "files": ["boards/main/tracks/a.json", "boards/main/tracks/b.json"],
            "concerns": {"board": "main", "refs": ["main:track/a", "main:track/b"]},
            "cause": "both", "message": "board main: both sides routed …", "choices": [],
            "repairs": [{"id": "drop_theirs", "summary": "s", "writes": [{"path": "boards/main/tracks/b.json", "change": "removed"}]},
                        {"id": "drop_ours", "summary": "s", "writes": [{"path": "boards/main/tracks/a.json", "change": "removed"}]}]}]);
        let rows = rows(&s);
        let r = rows.iter().find(|r| r.kind == "board_redundant").unwrap();
        assert_eq!(r.board.as_deref(), Some("main"));
        assert_eq!(r.actions[0].label, "Drop theirs");
        assert!(
            r.actions[0]
                .plan
                .iter()
                .any(|l| l == "removes boards/main/tracks/b.json"),
            "{:?}",
            r.actions[0].plan
        );
    }

    #[test]
    fn a_same_part_warning_is_a_row_with_its_keeps() {
        let mut s = status();
        s["warnings"] = json!([{"id": "same_part:tp/tp_ss", "kind": "same_part",
            "files": ["library/components/tp.json", "library/components/tp_ss.json"],
            "concerns": {"components": {"ours": "tp", "theirs": "tp_ss"}},
            "cause": "both", "message": "both sides added the same part …", "choices": [],
            "repairs": [{"id": "keep_ours", "keep": "tp", "drop": "tp_ss", "summary": "s", "writes": [
                {"path": "library/components/tp_ss.json", "change": "removed"},
                {"path": "blocks/top/components/r8.json", "change": "changed"}]}]}]);
        let rows = rows(&s);
        let r = rows.iter().find(|r| r.kind == "same_part").unwrap();
        assert_eq!(r.actions[0].label, "Keep ours");
        for want in [
            "removes library/components/tp_ss.json",
            "rewrites blocks/top/components/r8.json",
        ] {
            assert!(
                r.actions[0].plan.iter().any(|l| l == want),
                "{want}: {:?}",
                r.actions[0].plan
            );
        }
        assert!(r.hint.is_some());
    }

    #[test]
    fn a_duplicate_component_is_a_row_with_its_drops() {
        let mut s = status();
        s["warnings"] = json!([{"id": "duplicate:buck/0123456789abcdef", "kind": "component_redundant",
            "files": ["blocks/buck/components/c10.json", "blocks/buck/components/xq.json"],
            "concerns": {"block": "buck", "refs": ["buck/c10", "buck/xq"]},
            "cause": "both", "message": "block buck: both sides added the same part …", "choices": [],
            "repairs": [{"id": "drop_theirs", "summary": "s", "writes": [{"path": "blocks/buck/components/c10.json", "change": "removed"}]}]}]);
        let rows = rows(&s);
        let r = rows
            .iter()
            .find(|r| r.kind == "component_redundant")
            .unwrap();
        assert_eq!(r.block.as_deref(), Some("buck"));
        assert_eq!(r.actions[0].label, "Drop theirs");
        assert!(
            r.actions[0]
                .plan
                .iter()
                .any(|l| l == "removes blocks/buck/components/c10.json"),
            "{:?}",
            r.actions[0].plan
        );
        assert!(r.hint.is_some());
    }
}
