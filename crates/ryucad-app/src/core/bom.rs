//! The BOM tab: the bill of materials of the part the window shows, as
//! `bom.get` gives it (ryupdm reads it from the files, so a model whose
//! features fail still has one), indented or flat, its columns the CSV's.
//! Each line knows the occurrences that make its count, so choosing it
//! selects and frames them.
//!
//! A line's item number is its parent assembly's, edited in place and
//! saved with `bom.renumber` against the assembly's revision, as an agent
//! renumbers; a stale save conflicts, and the tab reads the BOM again and
//! says what changed rather than overwriting it.
//!
//! While the window compares, the tab reads `bom.diff` from the compared
//! revision to the working files and marks its lines: added, changed
//! (each changed cell with its old value) and removed (listed where they
//! were, in the removed colour).
//!
//! What the tab knows lives here, apart from egui, so the panel that
//! draws it (`ui::bom`) can move into a tile of its own unchanged.

use ryucad::error::Error;
use serde_json::Value;
use std::collections::BTreeMap;

/// What a compare says of a line.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Added,
    /// The old text of each cell that changed, by column.
    Changed(BTreeMap<usize, String>),
    /// Only the compared revision has it.
    Removed,
}

/// One line of the tab: a row of the indented BOM below its root, or of
/// the flat BOM.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Levels below the root: 1 for the root's children; 0 in the flat
    /// BOM.
    pub depth: usize,
    pub part: String,
    /// `working` or a label.
    pub rev: String,
    /// The assembly whose `part.json` gives this line its item number,
    /// and the revision it is read at (`working` or a label); none in
    /// the flat BOM.
    pub parent: Option<(String, String)>,
    /// Its item number in its parent (tree lines only).
    pub item: Option<u64>,
    /// One text per column, in the answer's `columns` order.
    pub cells: Vec<String>,
    /// Why it can't be read, or what it places that can't.
    pub problem: Option<String>,
    /// It lies inside an assembly bought whole.
    pub bought: bool,
    /// The occurrences that make its count, as references
    /// (`<root>/<instance>/…`).
    pub occurrences: Vec<String>,
    /// What the compare says of it, while the window compares.
    pub mark: Option<Mark>,
}

/// An item number being typed: the assembly that gives it, the part it
/// numbers, its number when the edit started, and the text typed.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemEdit {
    pub parent: String,
    pub part: String,
    pub was: Option<u64>,
    pub text: String,
    /// The assembly whose BOM it was typed in: another's hasn't its line.
    pub root: Option<String>,
}

impl ItemEdit {
    fn same_line(&self, other: &ItemEdit) -> bool {
        (&self.parent, &self.part) == (&other.parent, &other.part)
    }

    /// Whether something else than its number is typed.
    pub fn dirty(&self) -> bool {
        self.text.trim() != self.was.map(|n| n.to_string()).unwrap_or_default()
    }

    /// Its number is `now` since someone changed it.
    fn overtaken(&self, now: Option<u64>) -> String {
        let now = now.map_or("none".to_owned(), |n| n.to_string());
        format!(
            "Someone changed {}'s item numbers while you edited: {} is now {now} (you typed {})",
            self.parent,
            self.part,
            self.text.trim()
        )
    }
}

/// Export CSV…, while open: the BOM as the tab shows it (indented or
/// flat), written where `path` says from `bom.get`'s CSV, the same bytes
/// `ryucad bom --out` writes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BomExport {
    pub flat: bool,
    /// Where to write it, as typed or picked.
    pub path: String,
    /// The file written and how many bytes, once it has been.
    pub done: Option<(String, usize)>,
    pub error: Option<Error>,
    pub waiting: bool,
}

/// The largest item number (`files::MAX_ITEM`).
pub const MAX_ITEM: u64 = 99_999;

/// An item number as typed: a whole number from 1 to [`MAX_ITEM`].
pub fn item_number(text: &str) -> Result<u64, String> {
    match text.trim().parse::<u64>() {
        Ok(n) if (1..=MAX_ITEM).contains(&n) => Ok(n),
        _ => Err(format!(
            "an item number is a whole number from 1 to {MAX_ITEM}, not {:?}",
            text.trim()
        )),
    }
}

/// What the tab knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BomTab {
    /// Flat, not indented.
    pub flat: bool,
    /// The part whose BOM it is, once read.
    pub root: Option<String>,
    /// The CSV's columns, as the answer names them.
    pub columns: Vec<String>,
    /// The assembly itself, first in the indented BOM: its level is 0 and
    /// its occurrences are everything it places.
    pub top: Option<Line>,
    /// The indented BOM's lines, then (when `flat`) the flat BOM's.
    pub tree: Vec<Line>,
    pub flat_lines: Vec<Line>,
    pub findings: Vec<Finding>,
    /// The roots there are to choose from, when the window shows several
    /// parts and the project has no one root assembly.
    pub roots: Vec<String>,
    /// Why the last reading failed.
    pub error: Option<Error>,
    /// The line chosen, by its occurrences: they are this window's
    /// selection.
    pub chosen: Option<Vec<String>>,
    /// The item number being typed, and whether its `bom.renumber` is on
    /// its way.
    pub editing: Option<ItemEdit>,
    /// The others typed before it and not set.
    pub typed: Vec<ItemEdit>,
    pub saving: bool,
    /// A renumbering that conflicted, until the BOM is read again; then
    /// what changed, for people.
    pub conflict: Option<ItemEdit>,
    pub changed: Option<String>,
    /// The assembly's revision a refused renumbering named: what it is set
    /// against when nobody changed the number itself (#2540).
    pub again: Option<String>,
    /// Why the last renumbering was refused, other than a conflict.
    pub edit_error: Option<String>,
    /// `bom.diff` from the compared revision, while the window compares;
    /// or why it couldn't be read.
    pub diff: Option<Value>,
    pub diff_error: Option<Error>,
    /// Bumped whenever the lines or columns change: the tree's search
    /// words come from them (#1503).
    pub rev: u64,
}

/// A JSON value as a cell shows it: text as written, nothing for null.
fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// `"working"` or `{"label": L}` as people read it.
pub fn rev_text(v: &Value) -> String {
    v.get("label")
        .and_then(Value::as_str)
        .or(v.as_str())
        .unwrap_or("working")
        .to_owned()
}

/// A quantity as the CSV gives it: the count of a part counted `each`,
/// else its amount in the unit, else the count with no amount.
fn quantity(q: &Value) -> String {
    match q.get("text").and_then(Value::as_str) {
        Some(t) if q["uom"] != "each" => t.to_owned(),
        _ => text(&q["count"]),
    }
}

/// A line's part as requests name it: `<dependency>:<part>` for another
/// project's, so its item number is set (`bom.renumber`) and its flat
/// line matched by that.
fn line_part(row: &Value) -> String {
    match row["dependency"].as_str() {
        Some(d) => format!("{d}:{}", text(&row["part"])),
        None => text(&row["part"]),
    }
}

/// The cell of `column` for a row.
fn cell(row: &Value, column: &str, level: &str, item: &str) -> String {
    match column {
        "level" => level.to_owned(),
        "item" => item.to_owned(),
        "part" => text(&row["part"]),
        "revision" => rev_text(&row["rev"]),
        "quantity" => quantity(&row["quantity"]),
        "uom" => text(&row["uom"]),
        "make_buy" => text(&row["make_buy"]),
        "project" => text(&row["dependency"]),
        other => text(&row["properties"][other]),
    }
}

/// A problem as people read it: its message.
fn problem(row: &Value) -> Option<String> {
    let own = row["problem"]["message"].as_str().map(str::to_owned);
    let placed = row["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["message"].as_str())
        .collect::<Vec<_>>();
    match (own, placed.is_empty()) {
        (Some(p), _) => Some(p),
        (None, false) => Some(placed.join("; ")),
        (None, true) => None,
    }
}

/// An item number, or a flat row's numbers (`[{item}]`), as a cell
/// shows them.
fn item_text(v: &Value) -> String {
    match v.as_array() {
        Some(items) => {
            let mut out: Vec<String> = Vec::new();
            for i in items {
                let n = text(&i["item"]);
                if !out.contains(&n) {
                    out.push(n);
                }
            }
            out.join(";")
        }
        None => text(v),
    }
}

/// The children's changes of assembly `part` at `rev` in a `bom.diff`'s
/// `tree`, if it lists any.
fn children<'a>(diff: &'a Value, part: &str, rev: &str) -> Option<&'a Value> {
    diff["tree"]
        .as_array()?
        .iter()
        .find(|t| line_part(t) == part && rev_text(&t["rev"]) == rev)
        .map(|t| &t["children"])
}

/// A finding about the BOM: the part it is about, and what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub part: String,
    pub error: bool,
    pub message: String,
}

fn finding(f: &Value) -> Finding {
    Finding {
        part: line_part(f),
        error: f["severity"] == "error",
        message: text(&f["message"]),
    }
}

impl BomTab {
    /// Takes a `bom.get` answer: the indented BOM's (`tree`) or the flat
    /// one's (`flat`), whichever it holds. The refused item number, to set
    /// again as it was sent, if what refused it was a change to something
    /// else.
    pub fn take(&mut self, v: &Value) -> Option<ItemEdit> {
        self.error = None;
        self.roots.clear();
        self.root = v["root"].as_str().map(str::to_owned);
        self.columns = v["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::to_owned))
            .collect();
        self.findings = v["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .map(finding)
            .collect();
        if let Some(t) = v.get("tree") {
            self.tree = self.lines(t);
            self.top = Some(self.top(t));
        }
        if let Some(f) = v.get("flat") {
            self.flat_lines = self.flat(f);
        }
        self.mark();
        v.get("tree")?;
        if self.conflict.is_none() && !self.saving {
            self.moved();
        }
        if let Some(c) = self.conflict.take() {
            let line = self
                .tree
                .iter()
                .find(|l| l.part == c.part && l.parent.as_ref().is_some_and(|p| p.0 == c.parent));
            let now = line.and_then(|l| l.item);
            if line.is_some() && now == c.was && self.again.is_some() {
                return Some(c);
            }
            self.saving = false;
            self.again = None;
            if line.is_none() && c.root != self.root {
                self.edit_error = Some(format!(
                    "{}'s item number in {} wasn't set: another assembly was shown first",
                    c.part, c.parent
                ));
                return None;
            }
            // What is typed stays, to set over it on purpose.
            if line.is_none() {
                self.drop_edit(&c);
            } else if let Some(e) = self.edit_of(&c) {
                e.was = now;
            }
            self.changed = Some(c.overtaken(now));
        }
        None
    }

    /// What is typed over a number that is another now is typed over that
    /// one, and says so; what is typed over no line is gone, but not
    /// while another assembly is shown.
    fn moved(&mut self) {
        let mut edits: Vec<ItemEdit> = std::mem::take(&mut self.typed);
        edits.extend(self.editing.take());
        for mut e in edits {
            let line = (self.tree.iter())
                .find(|l| l.part == e.part && BomTab::editable(l) == Some(e.parent.as_str()));
            let Some(now) = line.map(|l| l.item) else {
                if e.root != self.root && e.dirty() {
                    self.typed.push(e);
                }
                continue;
            };
            if now != e.was && e.dirty() && item_number(&e.text).ok() != now {
                self.changed = Some(e.overtaken(now));
            }
            e.was = now;
            self.typed.extend(self.editing.replace(e));
        }
    }

    /// What is typed for the line `of` is of.
    fn edit_of(&mut self, of: &ItemEdit) -> Option<&mut ItemEdit> {
        (self.editing.iter_mut().chain(self.typed.iter_mut())).find(|e| e.same_line(of))
    }

    fn drop_edit(&mut self, of: &ItemEdit) {
        self.typed.retain(|e| !e.same_line(of));
        if self.editing.as_ref().is_some_and(|e| e.same_line(of)) {
            self.editing = None;
        }
    }

    /// What is typed for `line`, if anything is.
    pub fn typed_for(&self, line: &Line) -> Option<&ItemEdit> {
        let parent = BomTab::editable(line)?;
        (self.editing.iter().chain(&self.typed)).find(|e| e.part == line.part && e.parent == parent)
    }

    /// `text` is typed for `line`: its number itself puts it back.
    pub fn type_item(&mut self, line: &Line, text: String) {
        self.edit(line);
        if let Some(e) = &mut self.editing {
            e.text = text;
            if !e.dirty() {
                self.editing = None;
            }
        }
    }

    /// `line`'s number is put back.
    pub fn put_back(&mut self, line: &Line) {
        self.edit(line);
        self.editing = None;
    }

    /// `sent` is set: its number isn't being typed any more, unless
    /// something else was typed since.
    pub fn set(&mut self, sent: &ItemEdit) {
        // The lines say so before the BOM is read again.
        let n = item_number(&sent.text).ok();
        let at = self.columns.iter().position(|c| c == "item");
        for l in &mut self.tree {
            if l.part == sent.part && BomTab::editable(l) == Some(sent.parent.as_str()) {
                l.item = n;
                if let Some(c) = at.and_then(|i| l.cells.get_mut(i)) {
                    *c = sent.text.trim().to_owned();
                }
            }
        }
        self.rev += 1;
        let Some(e) = self.edit_of(sent) else {
            return;
        };
        // Opened again since and not typed in: it was sent before that.
        let untyped = item_number(&e.text).ok() == e.was;
        if untyped || e.text.trim() == sent.text.trim() {
            self.drop_edit(sent);
        } else {
            e.was = n;
        }
    }

    /// The assembly whose item number a line's is, when it can be edited:
    /// an indented line whose parent is read at `working` (a release's
    /// numbers are what it released).
    pub fn editable(line: &Line) -> Option<&str> {
        match &line.parent {
            Some((p, rev)) if rev == "working" => Some(p),
            _ => None,
        }
    }

    /// Starts typing a line's item number, or goes on with what was typed
    /// for it; what is typed for another line is kept.
    pub fn edit(&mut self, line: &Line) {
        let Some(parent) = BomTab::editable(line) else {
            return;
        };
        self.edit_error = None;
        self.changed = None;
        if self.is_editing(line) {
            return;
        }
        let new = ItemEdit {
            parent: parent.to_owned(),
            part: line.part.clone(),
            was: line.item,
            text: line.item.map(|n| n.to_string()).unwrap_or_default(),
            root: self.root.clone(),
        };
        let at = self.typed.iter().position(|e| e.same_line(&new));
        let next = at.map_or(new, |i| self.typed.remove(i));
        let last = self.editing.replace(next);
        self.typed.extend(last.filter(ItemEdit::dirty));
    }

    /// Whether `line`'s item number is the one being typed.
    pub fn is_editing(&self, line: &Line) -> bool {
        self.editing.as_ref().is_some_and(|e| {
            e.part == line.part && BomTab::editable(line) == Some(e.parent.as_str())
        })
    }

    /// A reading failed: several roots to choose from, or why.
    pub fn failed(&mut self, e: Error) {
        // A renumbering waiting for this reading isn't set: its text stays.
        if self.conflict.take().is_some() {
            self.saving = false;
            self.again = None;
            self.edit_error =
                Some("the BOM couldn't be read again, so the number wasn't set".into());
        }
        self.roots = e.details["roots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect();
        self.top = None;
        self.tree.clear();
        self.flat_lines.clear();
        self.root = None;
        self.error = Some(e);
        self.rev += 1;
    }

    /// What the tab shows now.
    pub fn shown(&self) -> &[Line] {
        if self.flat {
            &self.flat_lines
        } else {
            &self.tree
        }
    }

    /// The indented BOM below `root`, depth first, each line with the
    /// level the CSV gives it.
    fn lines(&self, root: &Value) -> Vec<Line> {
        let mut out = Vec::new();
        let name = text(&root["part"]);
        let at = vec![name.clone()];
        self.walk(root, &at, "", 1, &mut out);
        out
    }

    /// The line of the assembly itself.
    fn top(&self, root: &Value) -> Line {
        Line {
            depth: 0,
            part: line_part(root),
            rev: rev_text(&root["rev"]),
            parent: None,
            item: None,
            cells: (self.columns.iter())
                .map(|c| cell(root, c, "0", ""))
                .collect(),
            problem: problem(root),
            bought: false,
            occurrences: (self.tree.iter())
                .filter(|l| l.depth == 1)
                .flat_map(|l| l.occurrences.iter().cloned())
                .collect(),
            mark: None,
        }
    }

    fn walk(&self, parent: &Value, at: &[String], level: &str, depth: usize, out: &mut Vec<Line>) {
        let owner = (text(&parent["part"]), rev_text(&parent["rev"]));
        for (i, row) in parent["children"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let item = row["item"].as_u64();
            let step = item.unwrap_or(i as u64 + 1);
            let level = if level.is_empty() {
                step.to_string()
            } else {
                format!("{level}.{step}")
            };
            let item_text = item.map(|n| n.to_string()).unwrap_or_default();
            let occurrences: Vec<String> = at
                .iter()
                .flat_map(|p| {
                    row["instances"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(move |i| format!("{p}/{i}"))
                })
                .collect();
            out.push(Line {
                depth,
                part: line_part(row),
                rev: rev_text(&row["rev"]),
                parent: Some(owner.clone()),
                item,
                cells: self
                    .columns
                    .iter()
                    .map(|c| cell(row, c, &level, &item_text))
                    .collect(),
                problem: problem(row),
                bought: row["bought"] == true,
                occurrences: occurrences.clone(),
                mark: None,
            });
            self.walk(row, &occurrences, &level, depth + 1, out);
        }
    }

    /// The flat BOM's lines, each with the occurrences of the indented
    /// lines of its part and revision.
    fn flat(&self, rows: &Value) -> Vec<Line> {
        rows.as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                let (part, rev) = (line_part(row), rev_text(&row["rev"]));
                let mut items: Vec<String> = Vec::new();
                for i in row["items"].as_array().into_iter().flatten() {
                    let n = text(&i["item"]);
                    if !items.contains(&n) {
                        items.push(n);
                    }
                }
                let occurrences = self
                    .tree
                    .iter()
                    .filter(|l| l.part == part && l.rev == rev)
                    .flat_map(|l| l.occurrences.iter().cloned())
                    .collect();
                Line {
                    depth: 0,
                    cells: self
                        .columns
                        .iter()
                        .map(|c| cell(row, c, "", &items.join(";")))
                        .collect(),
                    part,
                    rev,
                    parent: None,
                    item: None,
                    problem: problem(row),
                    bought: false,
                    occurrences,
                    mark: None,
                }
            })
            .collect()
    }

    /// Takes a compare's `bom.diff` (none when the window stops
    /// comparing) and marks the lines by it.
    pub fn take_diff(&mut self, diff: Option<&Value>) {
        self.diff = diff.cloned();
        self.diff_error = None;
        self.mark();
    }

    pub fn diff_failed(&mut self, e: Error) {
        self.diff = None;
        self.diff_error = Some(e);
        self.mark();
    }

    /// The compare's counts, for people: `1 new, 2 changed, 0 removed`.
    pub fn summary(&self) -> Option<String> {
        let s = &self.diff.as_ref()?["summary"];
        Some(format!(
            "{} new, {} changed, {} removed",
            s["added"], s["changed"], s["removed"]
        ))
    }

    /// Marks the lines by the diff, removed lines put back where they
    /// were: under their parent in the indented BOM, last in the flat one.
    fn mark(&mut self) {
        self.rev += 1;
        self.tree.retain(|l| l.mark != Some(Mark::Removed));
        self.flat_lines.retain(|l| l.mark != Some(Mark::Removed));
        for l in self.tree.iter_mut().chain(self.flat_lines.iter_mut()) {
            l.mark = None;
        }
        let Some(diff) = self.diff.clone() else {
            return;
        };
        // The indented BOM: each line by its parent's children's changes,
        // what an added line places added with it.
        let root = self.root.clone().unwrap_or_default();
        let lines = std::mem::take(&mut self.tree);
        let mut out: Vec<Line> = Vec::new();
        let mut added_at: Option<usize> = None;
        // The assemblies a line is under, by depth: the root at 0.
        let mut owners: Vec<(String, String)> = vec![(root.clone(), "working".to_owned())];
        for (i, mut l) in lines.iter().cloned().enumerate() {
            owners.truncate(l.depth);
            owners.push((l.part.clone(), l.rev.clone()));
            if added_at.is_some_and(|d| l.depth > d) {
                l.mark = Some(Mark::Added);
            } else {
                added_at = None;
                let kids = l.parent.as_ref().and_then(|(p, r)| children(&diff, p, r));
                l.mark = kids.and_then(|k| self.mark_of(k, &l));
                if l.mark == Some(Mark::Added) {
                    added_at = Some(l.depth);
                }
            }
            out.push(l);
            // Every assembly whose lines end here: what it no longer
            // places goes last among them.
            let next = lines.get(i + 1).map_or(0, |n| n.depth);
            for d in (next..=lines[i].depth).rev() {
                out.extend(self.removed_under(&diff, &owners[d], d + 1));
            }
        }
        if lines.is_empty() {
            out.extend(self.removed_under(&diff, &owners[0], 1));
        }
        self.tree = out;
        // The flat BOM.
        if !self.flat_lines.is_empty() || self.flat {
            let f = &diff["flat"];
            let mut lines = std::mem::take(&mut self.flat_lines);
            for l in &mut lines {
                l.mark = self.mark_of(f, l);
            }
            lines.extend(self.removed(f, None, 0));
            self.flat_lines = lines;
        }
    }

    /// What `changes` (`{added, removed, changed}`) says of a line.
    fn mark_of(&self, changes: &Value, l: &Line) -> Option<Mark> {
        let same = |e: &Value| {
            let rev = e["rev"].get("to").unwrap_or(&e["rev"]);
            // Another project's part by `<dependency>:<part>`, as its
            // line is keyed (#427).
            line_part(e) == l.part && rev_text(rev) == l.rev
        };
        let list = |k: &str| changes[k].as_array().into_iter().flatten();
        if list("added").any(same) {
            return Some(Mark::Added);
        }
        let c = list("changed").find(|e| same(e))?;
        let mut old = BTreeMap::new();
        for (i, column) in self.columns.iter().enumerate() {
            let was = match column.as_str() {
                "revision" => c["rev"].get("from").map(rev_text),
                "quantity" => c["quantity"].get("from").map(quantity),
                "item" => c
                    .get("item")
                    .or(c.get("items"))
                    .and_then(|x| x.get("from"))
                    .map(item_text),
                // Properties as written: one that wasn't was the default
                // its cell shows.
                other => c["properties"][other]
                    .get("from")
                    .map(|v| match (other, v) {
                        ("uom", Value::Null) => "each".to_owned(),
                        ("make_buy", Value::Null) => "make".to_owned(),
                        _ => text(v),
                    }),
            };
            if let Some(w) = was {
                old.insert(i, w);
            }
        }
        Some(Mark::Changed(old))
    }

    /// The lines `owner` (an assembly, by part and revision) placed at
    /// the compared revision and places no more.
    fn removed_under(&self, diff: &Value, owner: &(String, String), depth: usize) -> Vec<Line> {
        match children(diff, &owner.0, &owner.1) {
            Some(k) => self.removed(k, Some(owner.clone()), depth),
            None => Vec::new(),
        }
    }

    /// The lines only the compared revision has, from `changes`'s
    /// `removed`.
    fn removed(
        &self,
        changes: &Value,
        parent: Option<(String, String)>,
        depth: usize,
    ) -> Vec<Line> {
        changes["removed"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                let item = row
                    .get("item")
                    .or(row.get("items"))
                    .map(item_text)
                    .unwrap_or_default();
                Line {
                    depth,
                    part: line_part(row),
                    rev: rev_text(&row["rev"]),
                    parent: parent.clone(),
                    item: None,
                    cells: self
                        .columns
                        .iter()
                        .map(|c| cell(row, c, "", &item))
                        .collect(),
                    problem: None,
                    bought: false,
                    occurrences: Vec::new(),
                    mark: Some(Mark::Removed),
                }
            })
            .collect()
    }

    /// Every part the BOM reads: its root and each line's. A change to
    /// any of them may change it.
    pub fn reads(&self, part: &str) -> bool {
        self.root.as_deref() == Some(part) || self.tree.iter().any(|l| l.part == part)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ryucad::error::Code;
    use serde_json::json;

    pub const COLUMNS: [&str; 12] = [
        "level",
        "item",
        "number",
        "name",
        "part",
        "revision",
        "quantity",
        "uom",
        "make_buy",
        "material",
        "description",
        "finish",
    ];

    /// `asm` places two `p@A` (item 1) and a bought `kit` (item 2)
    /// holding two tubes counted in metres, one of them a pattern's copy.
    pub fn answer() -> Value {
        json!({
            "schema": 1, "root": "asm", "rev": "working", "columns": COLUMNS,
            "findings": [{"severity": "warning", "code": "bom_item_missing",
                          "message": "kit gives tube no item number"}],
            "tree": {"part": "asm", "rev": "working", "kind": "assembly", "children": [
                {"part": "p", "rev": {"label": "A"}, "item": 1, "instances": ["p1", "p2"],
                 "quantity": {"count": 2, "uom": "each"}, "uom": "each", "make_buy": "make",
                 "properties": {"number": "100", "name": "Plate", "finish": "anodized"}},
                {"part": "kit", "rev": "working", "item": 2, "instances": ["k"],
                 "kind": "assembly", "quantity": {"count": 1, "uom": "each"}, "uom": "each",
                 "make_buy": "buy", "properties": {"name": "Tube, kit"}, "children": [
                    {"part": "tube", "rev": "working", "instances": ["t1", "row:1/t1"],
                     "bought": true, "uom": "m", "make_buy": "make", "properties": {},
                     "quantity": {"count": 2, "uom": "m", "value": 0.5, "text": "0.5 m"}},
                    {"part": "gone", "rev": "working", "instances": ["g"], "kind": "unknown",
                     "bought": true, "uom": "each", "quantity": {"count": 1, "uom": "each"},
                     "problem": {"code": "not_found", "message": "no part gone"}},
                ]},
            ]},
        })
    }

    fn flat() -> Value {
        json!({
            "schema": 1, "root": "asm", "columns": COLUMNS, "findings": [],
            "flat": [
                {"part": "p", "rev": {"label": "A"}, "uom": "each", "make_buy": "make",
                 "quantity": {"count": 2, "uom": "each"},
                 "items": [{"assembly": "asm", "rev": "working", "item": 1}],
                 "properties": {"number": "100", "name": "Plate"}},
                {"part": "kit", "rev": "working", "uom": "each", "make_buy": "buy",
                 "quantity": {"count": 1, "uom": "each"},
                 "items": [{"assembly": "asm", "rev": "working", "item": 2},
                           {"assembly": "other", "rev": "working", "item": 2}],
                 "properties": {}},
            ],
        })
    }

    #[test]
    fn a_foreign_line_says_its_dependency_and_numbers_by_it() {
        let mut columns: Vec<&str> = COLUMNS.to_vec();
        columns.push("project");
        let v = json!({"schema": 1, "root": "asm", "rev": "working", "columns": columns,
            "findings": [], "problems": [],
            "tree": {"part": "asm", "rev": "working", "kind": "assembly", "properties": {},
                     "quantity": {"count": 1, "uom": "each"}, "children": [
                {"part": "m6-bolt", "project": "aa", "dependency": "fasteners",
                 "rev": {"label": "B"}, "kind": "part", "properties": {"number": "B-6"},
                 "quantity": {"count": 4, "uom": "each"}, "instances": ["b1"], "item": 2}]}});
        let mut t = BomTab::default();
        t.take(&v);
        let line = t.tree[0].clone();
        let at = t.columns.iter().position(|c| c == "project").unwrap();
        assert_eq!(line.cells[at], "fasteners");
        assert_eq!(line.part, "fasteners:m6-bolt");
        // The Part column still names the part itself.
        let part = t.columns.iter().position(|c| c == "part").unwrap();
        assert_eq!(line.cells[part], "m6-bolt");
        t.edit(&line);
        assert_eq!(t.editing.as_ref().unwrap().part, "fasteners:m6-bolt");
    }

    fn tab() -> BomTab {
        let mut t = BomTab::default();
        t.take(&answer());
        t
    }

    #[test]
    fn every_change_of_the_lines_moves_the_revision() {
        // The tree's search words come from the lines (#1503).
        let mut t = BomTab::default();
        let mut at = t.rev;
        let mut moved = |t: &BomTab, what: &str| {
            assert!(t.rev > at, "{what} kept the revision");
            at = t.rev;
        };
        t.take(&answer());
        moved(&t, "take");
        t.take_diff(Some(&json!({"summary": {}})));
        moved(&t, "take_diff");
        t.diff_failed(Error::new(Code::Internal, "no"));
        moved(&t, "diff_failed");
        t.failed(Error::new(Code::Internal, "no"));
        moved(&t, "failed");
    }

    #[test]
    fn the_indented_bom_is_lines_with_the_csvs_cells_and_levels() {
        let t = tab();
        let parts: Vec<(&str, usize)> = t.tree.iter().map(|l| (l.part.as_str(), l.depth)).collect();
        assert_eq!(parts, [("p", 1), ("kit", 1), ("tube", 2), ("gone", 2)]);
        assert_eq!(
            t.tree[0].cells,
            [
                "1", "1", "100", "Plate", "p", "A", "2", "each", "make", "", "", "anodized"
            ]
        );
        // No item number: its place among its siblings.
        assert_eq!(&t.tree[2].cells[..2], ["2.1", ""]);
        assert_eq!(t.tree[2].cells[6], "0.5 m");
        assert!(t.tree[2].bought);
        assert_eq!(t.tree[2].parent, Some(("kit".into(), "working".into())));
        assert_eq!(t.tree[3].problem.as_deref(), Some("no part gone"));
        assert_eq!(
            t.findings,
            [Finding {
                part: String::new(),
                error: false,
                message: "kit gives tube no item number".into()
            }]
        );
        assert!(t.reads("asm") && t.reads("tube") && !t.reads("bolt"));
    }

    #[test]
    fn a_line_knows_the_occurrences_that_make_its_count() {
        let t = tab();
        assert_eq!(t.tree[0].occurrences, ["asm/p1", "asm/p2"]);
        assert_eq!(t.tree[2].occurrences, ["asm/k/t1", "asm/k/row:1/t1"]);
    }

    #[test]
    fn the_flat_bom_gathers_its_lines_occurrences_and_numbers() {
        let mut t = tab();
        t.flat = true;
        t.take(&flat());
        let shown = t.shown();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].occurrences, ["asm/p1", "asm/p2"]);
        assert_eq!(&shown[1].cells[..2], ["", "2"]);
        assert_eq!(shown[1].parent, None);
        // The tree stays, for the occurrences and for switching back.
        assert_eq!(t.tree.len(), 4);
    }

    #[test]
    fn item_numbers_are_edited_where_the_parent_is_working() {
        let mut t = tab();
        // p's parent is the root, read at working; tube's is the kit.
        assert_eq!(BomTab::editable(&t.tree[0]), Some("asm"));
        assert_eq!(BomTab::editable(&t.tree[2]), Some("kit"));
        let mut at_label = t.tree[2].clone();
        at_label.parent = Some(("kit".into(), "B".into()));
        assert_eq!(BomTab::editable(&at_label), None);
        let p = t.tree[0].clone();
        t.edit(&p);
        assert!(t.is_editing(&p) && !t.is_editing(&t.tree[1]));
        assert_eq!(t.editing.as_ref().unwrap().text, "1");
        assert_eq!(item_number(" 7 "), Ok(7));
        assert!(item_number("0").is_err());
        assert!(item_number("100000").is_err());
        assert!(item_number("2.5").is_err());
    }

    #[test]
    fn numbers_typed_in_several_lines_are_all_kept_until_set() {
        let mut t = tab();
        let (p, kit) = (t.tree[0].clone(), t.tree[1].clone());
        t.type_item(&p, "5".into());
        t.type_item(&kit, "6".into());
        assert_eq!(t.typed_for(&p).unwrap().text, "5");
        assert_eq!(t.typed_for(&kit).unwrap().text, "6");
        // Its own number typed again is nothing typed.
        t.type_item(&kit, "2".into());
        assert_eq!(t.typed_for(&kit), None);
        // Set, the line says so at once; what is typed since stays.
        let sent = t.typed_for(&p).unwrap().clone();
        t.type_item(&kit, "7".into());
        t.set(&sent);
        assert_eq!((t.tree[0].item, &*t.tree[0].cells[1]), (Some(5), "5"));
        assert_eq!(t.typed_for(&p), None);
        assert_eq!(t.typed_for(&kit).unwrap().text, "7");
        t.put_back(&kit);
        assert_eq!((t.typed_for(&kit), &t.editing), (None, &None));
    }

    /// An agent sets a number while another is typed over it: what is
    /// typed stays, over the new one, and the tab says so.
    #[test]
    fn a_number_changed_under_what_is_typed_is_said() {
        let mut t = tab();
        let (p, kit) = (t.tree[0].clone(), t.tree[1].clone());
        t.type_item(&p, "5".into());
        t.type_item(&kit, "6".into());
        t.take(&answer());
        assert_eq!(t.changed, None);
        let mut v = answer();
        v["tree"]["children"][0]["item"] = json!(3);
        t.take(&v);
        let said = t.changed.clone().expect("said");
        assert!(said.contains("p is now 3 (you typed 5)"), "{said}");
        let e = t.typed_for(&t.tree[0].clone()).unwrap().clone();
        assert_eq!((e.was, &*e.text), (Some(3), "5"));
        assert_eq!(t.typed_for(&kit).unwrap().text, "6");
        // Its line gone, so is what was typed for it.
        v["tree"]["children"] = json!([]);
        t.take(&v);
        assert!(t.editing.is_none() && t.typed.is_empty());
    }

    /// Another assembly shown for a while takes nothing typed away: its
    /// BOM hasn't the line, which isn't the line gone.
    #[test]
    fn what_is_typed_waits_while_another_assembly_is_shown() {
        let mut t = tab();
        let (p, kit) = (t.tree[0].clone(), t.tree[1].clone());
        t.type_item(&p, "5".into());
        t.type_item(&kit, "6".into());
        let mut other = answer();
        other["root"] = json!("other");
        other["tree"]["part"] = json!("other");
        other["tree"]["children"] = json!([]);
        t.take(&other);
        assert_eq!(t.changed, None);
        // Read again meanwhile, and shown again.
        t.take(&other);
        t.take(&answer());
        assert_eq!(t.typed_for(&p).map(|e| &*e.text), Some("5"));
        assert_eq!(t.typed_for(&kit).map(|e| &*e.text), Some("6"));
        // One refused meanwhile isn't set, and says that, not that
        // someone changed it.
        t.conflict = t.typed_for(&p).cloned();
        t.saving = true;
        t.take(&other);
        assert_eq!((t.saving, &t.changed), (false, &None));
        let said = t.edit_error.clone().expect("said");
        assert!(said.contains("another assembly"), "{said}");
        t.take(&answer());
        assert_eq!(t.typed_for(&p).map(|e| &*e.text), Some("5"));
        // Its line gone from its own assembly, so is what was typed.
        let mut v = answer();
        v["tree"]["children"] = json!([]);
        t.take(&v);
        assert!(t.editing.is_none() && t.typed.is_empty());
    }

    #[test]
    fn the_assembly_itself_is_first_and_places_everything() {
        let t = tab();
        let top = t.top.as_ref().unwrap();
        assert_eq!((&*top.part, &*top.cells[0], top.depth), ("asm", "0", 0));
        assert_eq!(top.occurrences, ["asm/p1", "asm/p2", "asm/k"]);
        assert_eq!(BomTab::editable(top), None);
    }

    #[test]
    fn a_conflict_says_what_changed_once_read_again() {
        let mut t = tab();
        t.conflict = Some(ItemEdit {
            parent: "asm".into(),
            part: "p".into(),
            was: Some(1),
            text: "5".into(),
            root: t.root.clone(),
        });
        let mut v = answer();
        v["tree"]["children"][0]["item"] = json!(3);
        t.take(&v);
        assert_eq!(
            t.changed.as_deref(),
            Some("Someone changed asm's item numbers while you edited: p is now 3 (you typed 5)")
        );
        assert!(t.conflict.is_none());
    }

    /// The answer's diff from a revision where asm placed one p@A, at
    /// item 3, and eight washers, and no kit.
    fn diff() -> Value {
        json!({"summary": {"added": 0, "removed": 1, "changed": 2},
            "tree": [
                {"part": "asm", "rev": "working", "children": {
                    "added": [{"part": "kit", "rev": "working"}],
                    "removed": [{"part": "washer", "rev": "working", "item": 4,
                                 "uom": "each", "make_buy": "buy",
                                 "quantity": {"count": 8, "uom": "each"},
                                 "properties": {"name": "Washer"}}],
                    "changed": [{"part": "p", "rev": {"label": "A"},
                                 "quantity": {"from": {"count": 1, "uom": "each"},
                                              "to": {"count": 2, "uom": "each"}},
                                 "item": {"from": 3, "to": 1},
                                 "properties": {"name": {"from": "Plate", "to": "Plate",
                                                         "revising": true}}}]}},
            ],
            "flat": {"added": [], "changed": [],
                     "removed": [{"part": "washer", "rev": "working",
                                  "quantity": {"count": 8, "uom": "each"},
                                  "items": [{"assembly": "asm", "item": 4}]}]}})
    }

    /// #427: a dependency's part added since the compared revision is
    /// painted new, in the indented and the flat BOM.
    #[test]
    fn a_compare_marks_an_added_dependency_line_new() {
        let row = json!({"part": "clip", "project": "aa", "dependency": "fasteners",
            "rev": {"label": "B"}, "kind": "part", "properties": {}, "uom": "each",
            "quantity": {"count": 1, "uom": "each"}, "instances": ["c1"], "item": 1});
        let mut t = BomTab::default();
        t.take(
            &json!({"schema": 1, "root": "stand", "rev": "working", "columns": COLUMNS,
            "findings": [], "problems": [],
            "tree": {"part": "stand", "rev": "working", "kind": "assembly", "properties": {},
                     "quantity": {"count": 1, "uom": "each"}, "children": [row.clone()]}}),
        );
        let added = json!({"part": "clip", "project": "aa", "dependency": "fasteners",
            "rev": {"label": "B"}});
        let diff = json!({"summary": {"added": 1, "removed": 0, "changed": 0},
            "tree": [{"part": "stand", "rev": "working",
                      "children": {"added": [added.clone()], "removed": [], "changed": []}}],
            "flat": {"added": [added], "removed": [], "changed": []}});
        t.take_diff(Some(&diff));
        assert_eq!(t.tree[0].part, "fasteners:clip");
        assert_eq!(t.tree[0].mark, Some(Mark::Added));
        t.flat = true;
        let mut flat_row = row;
        flat_row["items"] = json!([{"assembly": "stand", "rev": "working", "item": 1}]);
        t.take(
            &json!({"schema": 1, "root": "stand", "columns": COLUMNS, "findings": [],
            "flat": [flat_row]}),
        );
        assert_eq!(t.flat_lines[0].mark, Some(Mark::Added));
    }

    #[test]
    fn a_compare_marks_lines_added_changed_and_removed() {
        let mut t = tab();
        t.take_diff(Some(&diff()));
        let marks: Vec<(&str, Option<&Mark>)> = t
            .tree
            .iter()
            .map(|l| (l.part.as_str(), l.mark.as_ref()))
            .collect();
        let mut old = BTreeMap::new();
        old.insert(1, "3".to_owned());
        old.insert(3, "Plate".to_owned());
        old.insert(6, "1".to_owned());
        assert_eq!(
            marks,
            [
                ("p", Some(&Mark::Changed(old))),
                ("kit", Some(&Mark::Added)),
                // What an added assembly places is added with it.
                ("tube", Some(&Mark::Added)),
                ("gone", Some(&Mark::Added)),
                // The root's removed child, after its last line.
                ("washer", Some(&Mark::Removed)),
            ]
        );
        let washer = t.tree.last().unwrap();
        assert_eq!((washer.depth, &washer.cells[1]), (1, &"4".to_owned()));
        assert_eq!(t.summary().as_deref(), Some("0 new, 2 changed, 1 removed"));
        // Read again, the marks stay; the compare ended, they go.
        t.take(&answer());
        assert_eq!(t.tree.len(), 5);
        t.take_diff(None);
        assert_eq!(t.tree.len(), 4);
        assert!(t.tree.iter().all(|l| l.mark.is_none()));
        // The flat BOM lists the removed washer last, its numbers joined.
        t.take_diff(Some(&diff()));
        t.flat = true;
        t.take(&flat());
        let last = t.flat_lines.last().unwrap();
        assert_eq!(
            (last.part.as_str(), &last.cells[1]),
            ("washer", &"4".to_owned())
        );
        assert_eq!(last.mark, Some(Mark::Removed));
    }

    #[test]
    fn a_property_written_for_the_first_time_was_its_default() {
        let mut t = tab();
        let mut d = diff();
        d["tree"][0]["children"]["changed"][0]["properties"] = json!({
            "make_buy": {"from": null, "to": "buy", "revising": true},
            "uom": {"from": null, "to": "m", "revising": true},
        });
        t.take_diff(Some(&d));
        let Some(Mark::Changed(old)) = &t.tree[0].mark else {
            panic!("p is changed: {:?}", t.tree[0].mark);
        };
        let at = |c: &str| t.columns.iter().position(|x| x == c).unwrap();
        assert_eq!(old.get(&at("make_buy")).map(String::as_str), Some("make"));
        assert_eq!(old.get(&at("uom")).map(String::as_str), Some("each"));
    }

    #[test]
    fn several_roots_are_offered() {
        let mut t = tab();
        let e =
            Error::new(Code::InvalidParam, "no one root").with("roots", json!(["asm", "other"]));
        t.failed(e);
        assert_eq!(t.roots, ["asm", "other"]);
        assert!(t.tree.is_empty() && t.root.is_none());
    }
}
