//! Bills of materials, from files alone ([`crate::structure`]): an
//! assembly's indented BOM (each assembly's children by part and
//! revision, with how many each parent places) and its flat BOM (every
//! leaf with its total), and what makes either unsound.
//!
//! A leaf is a part, or an assembly bought whole (`make_buy: buy`), whose
//! children the indented BOM still lists, marked `bought`, but the flat
//! BOM doesn't sum: you buy the motor, not its screws. A part counted in
//! anything but `each` is quantified by its `amount` per occurrence. A
//! row's item number is the one its parent's `part.json` gives its part
//! ([`crate::items`]).
//!
//! A reader that follows other projects' releases
//! ([`crate::structure::Others`]) follows foreign instances into their
//! projects at any depth: their rows are keyed by project, part and
//! revision, and carry the project and the name the reading project's
//! manifest (else the first other project's) gives it.

pub mod xlsx;

use crate::config::Scheme;
use crate::label;
use crate::lines::{custom, field};
use crate::structure::{Node, Reader, driven_keys, occurrences_with};
use ryu_doc::error::{Code, Error, Result};
use ryu_doc::id::{Id, ProjectId};
use ryucad_doc::doc::assembly::{Rev, snap_origin};
use ryucad_doc::doc::files::{PartKind, item_key};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The version of the shape `bom`, `bom diff` and `where-used` answer
/// with. Adding a field is not a change; changing or removing one is.
pub const SCHEMA: u64 = 1;

/// One row of an indented BOM: a part at a revision, as its parent
/// places it.
#[derive(Clone, Debug)]
pub struct Row {
    pub part: Id,
    /// Its revision; another project's part is at a [`Rev::Foreign`].
    pub rev: Rev,
    /// The name people know its project by, for another project's part.
    pub dependency: Option<String>,
    /// How many times its parent places it (1 for the root).
    pub count: u64,
    /// The instances and copies that place it, as paths in the parent.
    pub instances: Vec<String>,
    /// Its item number in its parent: none for the root, or where the
    /// parent gives its part none.
    pub item: Option<u32>,
    /// Its files, or why they can't be read.
    pub node: Result<Arc<Node>>,
    /// It lies inside an assembly bought whole.
    pub bought: bool,
    /// What it places, when it is an assembly.
    pub children: Vec<Row>,
    /// The reference parts it places (`role: reference`, ryucad 52.E):
    /// set aside from `children`, never expanded, in no BOM's lines.
    pub references: Vec<Row>,
    /// Its children were left out below the depth asked for.
    pub truncated: bool,
    /// Its own features that place nothing that can be read.
    pub problems: Vec<Error>,
}

impl Row {
    /// The other project it is a part of, `None` for the reading
    /// project's own.
    pub fn project(&self) -> Option<&ProjectId> {
        self.rev.project()
    }

    /// What tells it apart from rows of other parts: its part, or
    /// `<project ID>:<part>` for another project's ([`item_key`]).
    pub fn key(&self) -> Id {
        item_key(&self.part, &self.rev)
    }

    /// It is bought whole: `make_buy` is `buy`.
    pub fn buy(&self) -> bool {
        self.node
            .as_ref()
            .is_ok_and(|n| n.text("make_buy") == Some("buy"))
    }

    /// It is reference geometry (`role: reference`): placed for fit,
    /// in no BOM.
    pub fn reference(&self) -> bool {
        self.node
            .as_ref()
            .is_ok_and(|n| n.core("role") == Some("reference"))
    }

    pub fn is_assembly(&self) -> bool {
        self.node
            .as_ref()
            .is_ok_and(|n| n.kind() == Some(PartKind::Assembly))
    }

    /// The flat BOM sums it rather than what it places.
    pub fn is_leaf(&self) -> bool {
        !self.is_assembly() || self.buy()
    }

    /// Its unit of measure: `each` unless its properties say otherwise.
    pub fn uom(&self) -> String {
        self.node
            .as_ref()
            .ok()
            .and_then(|n| n.text("uom"))
            .unwrap_or("each")
            .to_owned()
    }

    /// How much of its unit of measure one occurrence uses: 1 for `each`,
    /// its `amount` otherwise; `None` when that is missing or unreadable.
    pub fn per(&self) -> Option<f64> {
        let uom = self.uom();
        if uom == "each" {
            return Some(1.0);
        }
        let n = self.node.as_ref().ok()?;
        crate::props::amount(n.core("amount")?, &uom).ok()
    }
}

/// The indented BOM of `part` at `rev`: its children and theirs, to
/// `depth` levels below it (all of them for `None`). Fails only when the
/// root can't be read; any child that can't is a row with its error.
pub fn tree(reader: &mut Reader, part: &Id, rev: &Rev, depth: Option<usize>) -> Result<Row> {
    let node = reader.node(part, rev)?;
    let mut root = Row {
        part: part.clone(),
        rev: rev.clone(),
        dependency: rev
            .project()
            .and_then(|p| reader.name(p))
            .map(str::to_owned),
        count: 1,
        instances: Vec::new(),
        item: None,
        node: Ok(node),
        bought: false,
        children: Vec::new(),
        references: Vec::new(),
        truncated: false,
        problems: Vec::new(),
    };
    let mut stack = vec![(part.clone(), rev.clone())];
    expand(reader, &mut root, &mut stack, depth, rev.label().is_some());
    Ok(root)
}

fn expand(
    reader: &mut Reader,
    row: &mut Row,
    stack: &mut Vec<(Id, Rev)>,
    depth: Option<usize>,
    released: bool,
) {
    if !row.is_assembly() {
        return;
    }
    if depth == Some(0) {
        row.truncated = true;
        return;
    }
    let node = row.node.as_ref().expect("an assembly reads").clone();
    let items = node
        .part
        .file
        .as_ref()
        .map(|f| f.items.clone())
        .unwrap_or_default();
    let part = node.part.clone();
    let (occ, problems) = occurrences_with(&part, &mut |_, p| driven_keys(reader, &part, p));
    row.problems = problems
        .into_iter()
        .map(|e| e.with("part", &row.part))
        .collect();
    // By part and revision, in the order they first appear.
    let mut groups: Vec<((Id, Rev), Vec<String>)> = Vec::new();
    for o in occ {
        let key = (o.part, o.rev);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, paths)) => paths.push(o.path),
            None => groups.push((key, vec![o.path])),
        }
    }
    let bought = row.bought || row.buy();
    for ((part, rev), instances) in groups {
        let node = if released && rev == Rev::Working {
            Err(Error::new(
                Code::InstanceNotReleased,
                format!(
                    "{} at {} places {part} as it is (working): a release holds only releases",
                    row.part,
                    row.rev.text()
                ),
            )
            .with("part", &part)
            .with("instances", &instances))
        } else if stack.contains(&(part.clone(), rev.clone())) {
            let path: Vec<String> = stack
                .iter()
                .map(|(p, r)| format!("{p} ({})", r.text()))
                .collect();
            Err(Error::new(
                Code::AssemblyCycle,
                format!(
                    "{part} ({}) places itself: {}",
                    rev.text(),
                    path.join(" > ")
                ),
            )
            .with("part", &part)
            .with("path", &path))
        } else {
            reader.node(&part, &rev)
        };
        let key = item_in(&part, &rev, node_project(row), reader.own());
        let mut child = Row {
            part: part.clone(),
            rev: rev.clone(),
            dependency: rev
                .project()
                .and_then(|p| reader.name(p))
                .map(str::to_owned),
            count: instances.len() as u64,
            instances,
            item: items.get(&key).copied(),
            node,
            bought,
            children: Vec::new(),
            references: Vec::new(),
            truncated: false,
            problems: Vec::new(),
        };
        if child.reference() {
            row.references.push(child);
            continue;
        }
        stack.push((part, rev.clone()));
        expand(
            reader,
            &mut child,
            stack,
            depth.map(|d| d - 1),
            released || rev.label().is_some(),
        );
        stack.pop();
        row.children.push(child);
    }
}

/// The project whose files `row` was read from: `None` for the reading
/// project's own.
fn node_project(row: &Row) -> Option<&ProjectId> {
    row.node.as_ref().ok().and_then(|n| n.project.as_ref())
}

/// The key of `part` at `rev` (as the reading project, `own`, sees it) in
/// the `items` of an assembly of project `of` (`None`: the reading
/// project's own): a part of `of`'s own is keyed by its ID, any other
/// project's by `<project ID>:<part>`.
fn item_in(part: &Id, rev: &Rev, of: Option<&ProjectId>, own: Option<&ProjectId>) -> Id {
    match (of, rev) {
        (None, r) => item_key(part, r),
        (Some(of), Rev::Foreign { project, .. }) if project == of => part.clone(),
        (Some(_), Rev::Label(_)) => own.map_or_else(|| part.clone(), |o| Id::foreign(o, part)),
        (Some(_), r) => item_key(part, r),
    }
}

/// An item number a leaf has in one assembly at one revision.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemOf {
    pub assembly: Id,
    pub rev: Rev,
    pub item: u32,
}

impl ItemOf {
    pub fn to_json(&self) -> Value {
        json!({"assembly": self.assembly, "rev": self.rev.to_json(), "item": self.item})
    }
}

/// One row of a flat BOM: a leaf, at a revision, with its total.
#[derive(Clone, Debug)]
pub struct Flat {
    /// The row as first met, walking the tree in order; its `count` is
    /// that place's, not the total.
    pub row: Row,
    /// How many occurrences every path from the root makes.
    pub total: u64,
    /// Its item number in each assembly that places it, as first met.
    pub items: Vec<ItemOf>,
}

/// Where a revision sorts: `working` first, then labels in `scheme`'s
/// order (`9` before `10`, `B` before `AA`), and labels the scheme doesn't
/// write last, by their text.
pub fn rev_order(scheme: Scheme, rev: &Rev) -> (u8, u64, String) {
    match rev {
        Rev::Working => (0, 0, String::new()),
        Rev::Label(l) | Rev::Foreign { label: l, .. } => {
            (1, label::index(scheme, l).unwrap_or(u64::MAX), l.clone())
        }
    }
}

/// The flat BOM of the indented `root` (read with no depth limit): every
/// leaf by project, part and revision with its total, sorted by part
/// number (parts without one last), then its project's name (the reading
/// project's own parts first), then part, then revision in `config`'s
/// label order. Part numbers aren't unique across projects: two projects'
/// parts with one number are two rows.
pub fn flat(root: &Row, config: &crate::config::Config) -> Vec<Flat> {
    let mut out: Vec<Flat> = Vec::new();
    fn walk(row: &Row, parent: Option<&Row>, times: u64, out: &mut Vec<Flat>) {
        if row.is_leaf() {
            let total = times * row.count;
            let at = match out
                .iter()
                .position(|f| f.row.part == row.part && f.row.rev == row.rev)
            {
                Some(i) => {
                    out[i].total += total;
                    i
                }
                None => {
                    out.push(Flat {
                        row: Row {
                            children: Vec::new(),
                            references: Vec::new(),
                            ..row.clone()
                        },
                        total,
                        items: Vec::new(),
                    });
                    out.len() - 1
                }
            };
            if let (Some(p), Some(item)) = (parent, row.item) {
                let of = ItemOf {
                    assembly: p.part.clone(),
                    rev: p.rev.clone(),
                    item,
                };
                if !out[at].items.contains(&of) {
                    out[at].items.push(of);
                }
            }
            return;
        }
        for c in &row.children {
            walk(c, Some(row), times * row.count, out);
        }
    }
    walk(root, None, 1, &mut out);
    let number = |f: &Flat| {
        f.row
            .node
            .as_ref()
            .ok()
            .and_then(|n| n.text("number").map(str::to_owned))
    };
    let rev = |f: &Flat| rev_order(config.revisions, &f.row.rev);
    let from = |f: &Flat| {
        (
            f.row.project().is_some(),
            f.row.dependency.clone(),
            f.row.project().cloned(),
        )
    };
    out.sort_by(|a, b| {
        let (na, nb) = (number(a), number(b));
        (na.is_none(), na, from(a), &a.row.part, rev(a)).cmp(&(
            nb.is_none(),
            nb,
            from(b),
            &b.row.part,
            rev(b),
        ))
    });
    out
}

/// The reference parts under `root` (`role: reference`), which no BOM
/// lists: each by project, part and revision, with how many occurrences
/// every path from the root makes, in the order the walk meets them.
/// Those inside an assembly bought whole are left out, as [`flat`] leaves
/// out all it holds (#1991).
pub fn references(root: &Row) -> Vec<Flat> {
    fn walk(row: &Row, times: u64, out: &mut Vec<Flat>) {
        if row.buy() {
            return;
        }
        let times = times * row.count;
        for r in &row.references {
            let total = times * r.count;
            match out
                .iter_mut()
                .find(|f| f.row.part == r.part && f.row.rev == r.rev)
            {
                Some(f) => f.total += total,
                None => out.push(Flat {
                    row: r.clone(),
                    total,
                    items: Vec::new(),
                }),
            }
        }
        for c in &row.children {
            walk(c, times, out);
        }
    }
    let mut out = Vec::new();
    walk(root, 1, &mut out);
    out
}

/// [`references`] as `bom.get` answers them: `[{part, rev, count,
/// project?, dependency?}]`.
pub fn references_json(root: &Row) -> Value {
    references(root)
        .iter()
        .map(|f| {
            let mut v = json!({"part": f.row.part, "rev": f.row.rev.to_json(), "count": f.total});
            if let Some(p) = f.row.project() {
                v["project"] = json!(p);
            }
            if let Some(d) = &f.row.dependency {
                v["dependency"] = json!(d);
            }
            v
        })
        .collect()
}

/// A quantity as output gives it: the count, and for a part counted in
/// anything but `each`, `count × amount` in its unit of measure.
pub fn quantity(row: &Row, count: u64) -> Value {
    let uom = row.uom();
    let mut v = json!({"count": count, "uom": uom});
    if uom != "each"
        && let Some(per) = row.per()
    {
        let value = snap_origin(per * count as f64);
        v["value"] = json!(value);
        v["text"] = json!(format!("{value} {uom}"));
    }
    v
}

/// What makes the BOM under `root` unsound, as `check` findings: a part
/// counted in anything but `each` with no `amount` (`bom_amount_missing`),
/// an assembly placing one part at two revisions (`bom_mixed_revisions`),
/// and an assembly read as it is (`working`) whose item numbers are
/// missing, shared or unused (`bom_item_missing`, `bom_item_duplicate`,
/// `bom_item_unused`: [`crate::items::faults`]; a release's numbers are
/// what it released). Each once, in the order the walk meets them.
pub fn findings(root: &Row) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    fn walk(row: &Row, out: &mut Vec<Value>, seen: &mut Vec<String>) {
        if row.uom() != "each" && row.per().is_none() {
            let key = format!("amount\0{}\0{:?}", row.part, row.rev);
            if !seen.contains(&key) {
                seen.push(key);
                let own = row.node.as_ref().is_ok_and(|n| {
                    n.properties
                        .as_ref()
                        .is_ok_and(|p| p.own.contains("amount"))
                });
                out.push(json!({
                    "code": "bom_amount_missing", "severity": "warning", "source": "bom",
                    "part": row.part, "rev": row.rev.to_json(),
                    "message": if own {
                        format!("{} is counted in {}, and this project's own property amount isn't how much one use takes, so a BOM can only count it", row.part, row.uom())
                    } else {
                        format!("{} is counted in {} but has no amount, so a BOM can only count it: set its amount (how much one use takes)", row.part, row.uom())
                    },
                }));
            }
        }
        if row.rev == Rev::Working
            && let Ok(n) = &row.node
        {
            let key = format!("items\0{}", row.part);
            if !seen.contains(&key) {
                seen.push(key);
                for e in crate::items::faults(&row.part, &n.part) {
                    let severity = match e.code {
                        Code::BomItemDuplicate => "error",
                        _ => "warning",
                    };
                    let mut f = json!({
                        "code": e.code, "severity": severity, "source": "bom",
                        "part": row.part, "parts": e.details["parts"], "message": e.message,
                    });
                    if let Some(n) = e.details.get("item") {
                        f["item"] = n.clone();
                    }
                    out.push(f);
                }
            }
        }
        // By project and part: another project's `bolt` isn't this one's.
        let mut revs: BTreeMap<Id, (&Row, Vec<&Rev>)> = BTreeMap::new();
        for c in &row.children {
            revs.entry(c.key())
                .or_insert((c, Vec::new()))
                .1
                .push(&c.rev);
        }
        for (k, (c, rs)) in revs {
            let key = format!("mixed\0{}\0{:?}\0{k}", row.part, row.rev);
            if rs.len() > 1 && !seen.contains(&key) {
                seen.push(key);
                let texts: Vec<String> = rs.iter().map(|r| r.text()).collect();
                let part = &c.part;
                let mut f = json!({
                    "code": "bom_mixed_revisions", "severity": "warning", "source": "bom",
                    "part": row.part, "child": part,
                    "revs": rs.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
                    "message": format!("{} places {part} at {}: one item, two revisions", row.part, texts.join(" and ")),
                });
                if let Some(p) = c.project() {
                    f["child_project"] = json!(p);
                }
                out.push(f);
            }
        }
        for c in &row.children {
            walk(c, out, seen);
        }
    }
    walk(root, &mut out, &mut seen);
    out
}

/// Everything under `root` that couldn't be read, as errors with the
/// part that holds them: rows' own errors and assemblies' features.
pub fn problems(root: &Row) -> Vec<Error> {
    let mut out = Vec::new();
    fn walk(row: &Row, out: &mut Vec<Error>) {
        if let Err(e) = &row.node {
            out.push(e.clone());
        }
        out.extend(row.problems.iter().cloned());
        for c in &row.children {
            walk(c, out);
        }
    }
    walk(root, &mut out);
    out
}

/// What a row says about its part, whatever its place: its revision,
/// what it is, its properties as written, where it was read.
fn about(row: &Row) -> Value {
    let mut v = json!({"part": row.part, "rev": row.rev.to_json(), "uom": row.uom()});
    if let Some(p) = row.project() {
        v["project"] = json!(p);
        v["dependency"] = json!(row.dependency.as_deref().unwrap_or(p.as_str()));
    }
    match &row.node {
        Ok(n) => {
            v["kind"] = json!(match n.kind() {
                Some(PartKind::Assembly) => "assembly",
                Some(PartKind::Part) => "part",
                None => "unknown",
            });
            v["make_buy"] = json!(n.text("make_buy").unwrap_or("make"));
            if let Some((s, m)) = sourced(row) {
                v["supplier"] = json!(s);
                v["mpn"] = json!(m);
            }
            v["properties"] = match &n.properties {
                Ok(p) => json!(p.values),
                Err(_) => json!({}),
            };
            if let Err(e) = &n.properties {
                v["problem"] = json!(e);
            }
            if let Err(e) = &n.part.file {
                v["problem"] = json!(e);
            }
            if let Some(c) = &n.commit {
                v["commit"] = json!(c);
            }
            if n.obsolete {
                v["obsolete"] = json!(true);
            }
        }
        Err(e) => {
            v["kind"] = json!("unknown");
            v["problem"] = json!(e);
        }
    }
    if row.bought {
        v["bought"] = json!(true);
    }
    v
}

/// An indented row as output gives it, `states` giving the state of each
/// part read at `working`.
pub fn row_json(row: &Row, states: &BTreeMap<Id, Value>) -> Value {
    let mut v = about(row);
    v["quantity"] = quantity(row, row.count);
    v["instances"] = json!(row.instances);
    if let Some(n) = row.item {
        v["item"] = json!(n);
    }
    if row.rev == Rev::Working
        && let Some(s) = states.get(&row.part)
    {
        v["state"] = s.clone();
    }
    if row.is_assembly() {
        v["children"] = row.children.iter().map(|c| row_json(c, states)).collect();
    }
    if row.truncated {
        v["truncated"] = json!(true);
    }
    if !row.problems.is_empty() {
        v["problems"] = json!(row.problems);
    }
    v
}

/// A flat row as output gives it.
pub fn flat_json(f: &Flat, states: &BTreeMap<Id, Value>) -> Value {
    let mut v = about(&f.row);
    v["quantity"] = quantity(&f.row, f.total);
    v["items"] = f.items.iter().map(ItemOf::to_json).collect();
    if f.row.rev == Rev::Working
        && let Some(s) = states.get(&f.row.part)
    {
        v["state"] = s.clone();
    }
    v
}

/// The CSV columns before the declared properties.
pub const CSV_COLUMNS: [&str; 11] = [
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
];

/// The last column, the name of a row's project, which a CSV has only when
/// some row is another project's part: CSVs of BOMs within one project
/// keep their columns.
pub const PROJECT_COLUMN: &str = "project";

/// Whether any row under `root` (itself included) is another project's.
pub fn has_foreign(root: &Row) -> bool {
    root.project().is_some() || root.children.iter().any(has_foreign)
}

/// The columns a BOM gains when some row is a component part (ryucad
/// 46.D), after the declared properties and before the project's.
pub const SOURCE_COLUMNS: [&str; 2] = ["supplier", "mpn"];

/// Columns a caller adds after [`SOURCE_COLUMNS`] and before
/// [`PROJECT_COLUMN`] (ryucad's prices, 46.E): their names, and each
/// row's cells at the count it is listed with (its own in the tree, its
/// total in the flat BOM).
pub struct Extra<'a> {
    pub columns: Vec<String>,
    pub cells: &'a dyn Fn(&Row, u64) -> Vec<String>,
}

/// A component part's supplier and part number, from its `component`
/// feature (the files already read; nothing rebuilt).
pub fn sourced(row: &Row) -> Option<(String, String)> {
    let n = row.node.as_ref().ok()?;
    n.part.features.values().find_map(|f| {
        let c = f.as_ref().ok()?.component()?;
        let s = c.supplier.as_ref()?;
        Some((s.name.clone(), s.mpn.clone()))
    })
}

/// Whether `row` is a component part: it has a `component` feature.
fn component(row: &Row) -> bool {
    row.node.as_ref().is_ok_and(|n| {
        n.part
            .features
            .values()
            .any(|f| f.as_ref().is_ok_and(|f| f.component().is_some()))
    })
}

/// Whether any row under `root` (itself included) is a component part.
pub fn has_components(root: &Row) -> bool {
    component(root) || root.children.iter().any(has_components)
}

/// A row's property `name` as a cell's text: a string as it is, any other
/// value as its JSON, nothing when the row has no such property (or its
/// properties don't read).
pub fn text_of(row: &Row, name: &str) -> String {
    let props = row
        .node
        .as_ref()
        .ok()
        .and_then(|n| n.properties.as_ref().ok());
    match props.and_then(|p| p.values.get(name)) {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// One row's cells in the CSV's columns ([`columns_with`]), the text every
/// format writes: CSV joins them, XLSX types them ([`xlsx`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn cells(
    level: &str,
    item: &str,
    row: &Row,
    count: u64,
    custom: &[String],
    with_source: bool,
    extra: Option<&Extra>,
    foreign: bool,
) -> Vec<String> {
    let text = |name: &str| text_of(row, name);
    let quantity = match quantity(row, count) {
        q if row.uom() == "each" => q["count"].to_string(),
        q => q.get("value").map(Value::to_string).unwrap_or_default(),
    };
    let rev = match &row.rev {
        Rev::Working => "working".to_owned(),
        Rev::Label(l) | Rev::Foreign { label: l, .. } => l.clone(),
    };
    let make_buy = match text("make_buy") {
        s if s.is_empty() && row.node.is_ok() => "make".to_owned(),
        s => s,
    };
    let mut fields = vec![
        level.to_owned(),
        item.to_owned(),
        text("number"),
        text("name"),
        row.part.to_string(),
        rev,
        quantity,
        row.uom(),
        make_buy,
        text("material"),
        text("description"),
    ];
    fields.extend(custom.iter().map(|c| text(c)));
    if with_source {
        let (s, m) = sourced(row).unwrap_or_default();
        fields.push(s);
        fields.push(m);
    }
    if let Some(e) = extra {
        fields.extend((e.cells)(row, count));
    }
    if foreign {
        fields.push(
            row.dependency
                .clone()
                .unwrap_or_else(|| row.project().map(ProjectId::to_string).unwrap_or_default()),
        );
    }
    fields
}

/// `cells` as one CSV line.
fn csv_line(cells: &[String]) -> String {
    let mut out = cells.iter().map(|f| field(f)).collect::<Vec<_>>().join(",");
    out.push('\n');
    out
}

/// The CSV's columns, in its order: [`CSV_COLUMNS`], then each declared
/// custom property in the order the settings give them, then
/// [`SOURCE_COLUMNS`] when some row is a component part (`sourced`), then
/// [`PROJECT_COLUMN`] when the BOM holds another project's parts
/// (`foreign`). `bom.get` answers them, so a table shows what the CSV
/// holds. A caller's columns ([`Extra`]) go after the source ones.
pub fn columns_with(
    config: &crate::config::Config,
    foreign: bool,
    sourced: bool,
    extra: &[String],
) -> Vec<String> {
    header(&custom(config), sourced, extra, foreign)
}

/// [`columns_with`] with no caller's columns.
pub fn columns(config: &crate::config::Config, foreign: bool, sourced: bool) -> Vec<String> {
    columns_with(config, foreign, sourced, &[])
}

fn header(custom: &[String], sourced: bool, extra: &[String], foreign: bool) -> Vec<String> {
    let mut h: Vec<String> = CSV_COLUMNS.iter().map(|c| (*c).to_owned()).collect();
    h.extend(custom.iter().cloned());
    if sourced {
        h.extend(SOURCE_COLUMNS.iter().map(|c| (*c).to_owned()));
    }
    h.extend(extra.iter().cloned());
    if foreign {
        h.push(PROJECT_COLUMN.to_owned());
    }
    h
}

/// The indented BOM under `root` as a table: the CSV's header, then every
/// row below the root in order with its depth (1 for the root's children)
/// and its cells ([`csv_tree_with`] joins them).
pub(crate) fn tree_table(
    root: &Row,
    config: &crate::config::Config,
    extra: Option<&Extra>,
) -> (Vec<String>, Vec<(usize, Vec<String>)>) {
    let custom = custom(config);
    let foreign = has_foreign(root);
    let src = has_components(root);
    let head = header(
        &custom,
        src,
        extra.map_or(&[][..], |e| &e.columns[..]),
        foreign,
    );
    #[allow(clippy::too_many_arguments)]
    fn walk(
        row: &Row,
        at: &str,
        depth: usize,
        custom: &[String],
        src: bool,
        extra: Option<&Extra>,
        foreign: bool,
        out: &mut Vec<(usize, Vec<String>)>,
    ) {
        for (i, c) in row.children.iter().enumerate() {
            let step = c.item.map_or(i as u64 + 1, u64::from);
            let level = if at.is_empty() {
                format!("{step}")
            } else {
                format!("{at}.{step}")
            };
            let item = c.item.map(|n| n.to_string()).unwrap_or_default();
            out.push((
                depth,
                cells(&level, &item, c, c.count, custom, src, extra, foreign),
            ));
            walk(c, &level, depth + 1, custom, src, extra, foreign, out);
        }
    }
    let mut lines = Vec::new();
    walk(root, "", 1, &custom, src, extra, foreign, &mut lines);
    (head, lines)
}

/// The flat BOM as a table: the CSV's header, then each row's cells
/// ([`csv_flat_with`] joins them).
pub(crate) fn flat_table(
    rows: &[Flat],
    config: &crate::config::Config,
    extra: Option<&Extra>,
) -> (Vec<String>, Vec<Vec<String>>) {
    let custom = custom(config);
    let foreign = rows.iter().any(|f| f.row.project().is_some());
    let src = rows.iter().any(|f| component(&f.row));
    let head = header(
        &custom,
        src,
        extra.map_or(&[][..], |e| &e.columns[..]),
        foreign,
    );
    let lines = rows
        .iter()
        .map(|f| {
            let mut items: Vec<String> = Vec::new();
            for i in &f.items {
                let n = i.item.to_string();
                if !items.contains(&n) {
                    items.push(n);
                }
            }
            cells(
                "",
                &items.join(";"),
                &f.row,
                f.total,
                &custom,
                src,
                extra,
                foreign,
            )
        })
        .collect();
    (head, lines)
}

/// A table as CSV: its header, then each line.
fn csv_of<'a>(head: &[String], lines: impl Iterator<Item = &'a Vec<String>>) -> String {
    let mut out = csv_line(head);
    for l in lines {
        out.push_str(&csv_line(l));
    }
    out
}

/// The indented BOM under `root` as CSV: a header, then every row below
/// the root in order, its `level` the path of item numbers down to it
/// (`1`, `1.2`, `1.2.1`), a row's place among its siblings where it has
/// no item number.
pub fn csv_tree(root: &Row, config: &crate::config::Config) -> String {
    csv_tree_with(root, config, None)
}

/// [`csv_tree`] with a caller's columns after the source ones.
pub fn csv_tree_with(root: &Row, config: &crate::config::Config, extra: Option<&Extra>) -> String {
    let (head, lines) = tree_table(root, config, extra);
    csv_of(&head, lines.iter().map(|(_, c)| c))
}

/// The flat BOM as CSV: a header, then each row, `level` left empty and
/// `item` its distinct item numbers in the order first met, joined by `;`
/// (a leaf placed by several assemblies may have several).
pub fn csv_flat(rows: &[Flat], config: &crate::config::Config) -> String {
    csv_flat_with(rows, config, None)
}

/// [`csv_flat`] with a caller's columns after the source ones.
pub fn csv_flat_with(
    rows: &[Flat],
    config: &crate::config::Config,
    extra: Option<&Extra>,
) -> String {
    let (head, lines) = flat_table(rows, config, extra);
    csv_of(&head, lines.iter())
}

/// One side of a comparison: a row with the count it is compared by, and
/// for a flat row its item numbers (a tree row's is its own `item`).
#[derive(Clone, Copy)]
struct Side<'a> {
    row: &'a Row,
    count: u64,
    items: Option<&'a [ItemOf]>,
}

impl Side<'_> {
    /// Its item numbers as output gives them: `items` for a flat row,
    /// `item` for a tree row.
    fn numbers(&self) -> (&'static str, Value) {
        match self.items {
            Some(items) => ("items", items.iter().map(ItemOf::to_json).collect()),
            None => ("item", json!(self.row.item)),
        }
    }
}

/// Pairs rows by project and part ([`Row::key`]): per part, equal
/// revisions first, then the rest in `scheme`'s label order; the rest of
/// each side is added or removed.
fn pair<'a>(
    from: Vec<Side<'a>>,
    to: Vec<Side<'a>>,
    scheme: Scheme,
) -> (Vec<Side<'a>>, Vec<Side<'a>>, Vec<(Side<'a>, Side<'a>)>) {
    let mut parts: Vec<Id> = from.iter().chain(&to).map(|s| s.row.key()).collect();
    parts.sort();
    parts.dedup();
    let (mut added, mut removed, mut both) = (Vec::new(), Vec::new(), Vec::new());
    for part in parts {
        let mut a: Vec<Side> = from
            .iter()
            .filter(|s| s.row.key() == part)
            .copied()
            .collect();
        let mut b: Vec<Side> = to.iter().filter(|s| s.row.key() == part).copied().collect();
        let key = |s: &Side| rev_order(scheme, &s.row.rev);
        a.sort_by_key(key);
        b.sort_by_key(key);
        let mut rest_a = Vec::new();
        for x in a {
            match b.iter().position(|y| y.row.rev == x.row.rev) {
                Some(j) => both.push((x, b.remove(j))),
                None => rest_a.push(x),
            }
        }
        let n = rest_a.len().min(b.len());
        let tail_b = b.split_off(n);
        let tail_a = rest_a.split_off(n);
        both.extend(rest_a.into_iter().zip(b));
        removed.extend(tail_a);
        added.extend(tail_b);
    }
    (added, removed, both)
}

fn properties(row: &Row) -> BTreeMap<String, Value> {
    row.node
        .as_ref()
        .ok()
        .and_then(|n| n.properties.as_ref().ok())
        .map(|p| p.values.clone())
        .unwrap_or_default()
}

/// What changed between two sides of one part, `None` when nothing did.
fn change(a: Side, b: Side, config: &crate::config::Config) -> Option<Value> {
    let mut v = json!({"part": b.row.part});
    if let Some(p) = b.row.project() {
        v["project"] = json!(p);
        v["dependency"] = json!(b.row.dependency.as_deref().unwrap_or(p.as_str()));
    }
    let mut changed = false;
    if a.row.rev != b.row.rev {
        v["rev"] = json!({"from": a.row.rev.to_json(), "to": b.row.rev.to_json()});
        changed = true;
    } else {
        v["rev"] = b.row.rev.to_json();
    }
    let (qa, qb) = (quantity(a.row, a.count), quantity(b.row, b.count));
    if qa != qb {
        v["quantity"] = json!({"from": qa, "to": qb});
        changed = true;
    }
    let ((key, na), (_, nb)) = (a.numbers(), b.numbers());
    if na != nb {
        v[key] = json!({"from": na, "to": nb});
        changed = true;
    }
    let (pa, pb) = (properties(a.row), properties(b.row));
    let mut props = serde_json::Map::new();
    for k in pa.keys().chain(pb.keys()) {
        let (x, y) = (pa.get(k), pb.get(k));
        if x != y && !props.contains_key(k) {
            let revising = config.decl(k).is_none_or(|d| d.revising);
            props.insert(k.clone(), json!({"from": x, "to": y, "revising": revising}));
        }
    }
    if !props.is_empty() {
        v["properties"] = Value::Object(props);
        changed = true;
    }
    changed.then_some(v)
}

/// The changes between two lists of rows: `{added, removed, changed}`.
fn compare(from: Vec<Side>, to: Vec<Side>, config: &crate::config::Config) -> Value {
    let (added, removed, both) = pair(from, to, config.revisions);
    let whole = |s: &Side| {
        let mut v = about(s.row);
        v["quantity"] = quantity(s.row, s.count);
        let (key, n) = s.numbers();
        if !n.is_null() {
            v[key] = n;
        }
        v
    };
    json!({
        "added": added.iter().map(whole).collect::<Vec<_>>(),
        "removed": removed.iter().map(whole).collect::<Vec<_>>(),
        "changed": both.iter().filter_map(|(a, b)| change(*a, *b, config)).collect::<Vec<_>>(),
    })
}

fn sides(f: &[Flat]) -> Vec<Side<'_>> {
    f.iter()
        .map(|f| Side {
            row: &f.row,
            count: f.total,
            items: Some(&f.items),
        })
        .collect()
}

fn kids(r: &Row) -> Vec<Side<'_>> {
    r.children
        .iter()
        .map(|c| Side {
            row: c,
            count: c.count,
            items: None,
        })
        .collect()
}

/// Every assembly under `root` (itself included), by part and revision,
/// as first met.
fn assemblies(root: &Row) -> Vec<&Row> {
    let mut out: Vec<&Row> = Vec::new();
    fn walk<'a>(row: &'a Row, out: &mut Vec<&'a Row>) {
        if row.is_assembly() && !out.iter().any(|r| r.part == row.part && r.rev == row.rev) {
            out.push(row);
        }
        for c in &row.children {
            walk(c, out);
        }
    }
    walk(root, &mut out);
    out
}

/// What changed from the BOM `from` to the BOM `to` (either may be
/// missing: then everything is added or removed), both read with no
/// depth limit, properties judged revising by `config`: the flat BOM's
/// rows (`flat`), each assembly both have whose children changed
/// (`tree`), the assemblies only one has (`assemblies`), and counts
/// (`summary`).
pub fn diff(from: Option<&Row>, to: Option<&Row>, config: &crate::config::Config) -> Value {
    let flats = |r: Option<&Row>| r.map(|r| flat(r, config)).unwrap_or_default();
    let (fa, fb) = (flats(from), flats(to));
    let flat = compare(sides(&fa), sides(&fb), config);
    let (aa, ab) = (
        from.map(assemblies).unwrap_or_default(),
        to.map(assemblies).unwrap_or_default(),
    );
    let key = |r: &Row| json!({"part": r.part, "rev": r.rev.to_json()});
    let mut tree = Vec::new();
    for b in &ab {
        let Some(a) = aa.iter().find(|a| a.part == b.part && a.rev == b.rev) else {
            continue;
        };
        let c = compare(kids(a), kids(b), config);
        let empty = ["added", "removed", "changed"]
            .iter()
            .all(|k| c[k].as_array().is_some_and(Vec::is_empty));
        if !empty {
            let mut v = key(b);
            v["children"] = c;
            tree.push(v);
        }
    }
    let only = |x: &[&Row], y: &[&Row]| -> Vec<Value> {
        x.iter()
            .filter(|r| !y.iter().any(|o| o.part == r.part && o.rev == r.rev))
            .map(|r| key(r))
            .collect()
    };
    let n = |k: &str| flat[k].as_array().map_or(0, Vec::len);
    json!({
        "summary": {"added": n("added"), "removed": n("removed"), "changed": n("changed")},
        "flat": flat,
        "tree": tree,
        "assemblies": {"added": only(&ab, &aa), "removed": only(&aa, &ab)},
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::state::tests::id;
    use crate::structure::tests::{block, files, instance};
    use crate::structure::{Cache, Reader};
    use ryu_doc::canonical;
    use ryucad_doc::doc::project::Project;
    use std::path::Path;

    /// `frame` places a plate, two `sub`s (an instance and a copy), two
    /// tubes and a bought motor; `sub` places two bolts, the motor one;
    /// each numbers its parts in the order it places them.
    pub(crate) fn frame() -> BTreeMap<String, Vec<u8>> {
        let w = || json!("working");
        let mut f = files(&[
            ("bolt", &[("b", block())]),
            ("plate", &[("b", block())]),
            ("tube", &[("b", block())]),
            (
                "sub",
                &[("b1", instance("bolt", w())), ("b2", instance("bolt", w()))],
            ),
            ("motor", &[("b1", instance("bolt", w()))]),
            (
                "frame",
                &[
                    ("base", instance("plate", w())),
                    ("s", instance("sub", w())),
                    (
                        "row",
                        json!({"type": "instance_pattern", "form": "linear", "instances": ["s"],
                               "direction": "x", "spacing": "10 mm", "count": 2}),
                    ),
                    ("t1", instance("tube", w())),
                    ("t2", instance("tube", w())),
                    ("m", instance("motor", w())),
                ],
            ),
        ]);
        let mut props = |part: &str, v: Value| {
            let mut v = v;
            v["kind"] = json!("ryupdm.properties");
            v["format"] = json!(if v.get("amount").is_some() { 2 } else { 1 });
            f.insert(
                format!("parts/{part}/properties.json"),
                canonical::to_string(&v).into_bytes(),
            );
        };
        props(
            "bolt",
            json!({"number": "100", "name": "Bolt", "make_buy": "buy"}),
        );
        props(
            "plate",
            json!({"number": "200", "name": "Plate", "material": "6061-T6"}),
        );
        props(
            "tube",
            json!({"number": "300", "uom": "m", "amount": "600 mm"}),
        );
        props("motor", json!({"number": "400", "make_buy": "buy"}));
        // Numbered as writes would number them.
        with_items(
            &mut f,
            "frame",
            json!({"plate": 1, "sub": 2, "tube": 3, "motor": 4}),
        );
        with_items(&mut f, "sub", json!({"bolt": 1}));
        with_items(&mut f, "motor", json!({"bolt": 1}));
        f
    }

    /// `f` with assembly `asm`'s item numbers set to `items`.
    pub(crate) fn with_items(f: &mut BTreeMap<String, Vec<u8>>, asm: &str, items: Value) {
        let path = format!("parts/{asm}/part.json");
        let mut list: Value = serde_json::from_slice(&f[&path]).unwrap();
        list["items"] = items;
        list["format"] = json!(3);
        f.insert(path, canonical::to_string(&list).into_bytes());
    }

    pub(crate) fn read(f: &BTreeMap<String, Vec<u8>>, part: &str, depth: Option<usize>) -> Row {
        let project = Project::load_from(Path::new(""), f).unwrap();
        let mut cache = Cache::new();
        let mut r = Reader::new(f, &project, None, None, &mut cache);
        tree(&mut r, &id(part), &Rev::Working, depth).unwrap()
    }

    /// `f` with `part`'s release `label` proposed, describing its files.
    pub(crate) fn released(
        f: &mut BTreeMap<String, Vec<u8>>,
        me: &ProjectId,
        part: &str,
        label: &str,
    ) {
        use crate::record::{BuiltWith, Record, Release};
        let r = Record::Release(Release {
            project: me.clone(),
            part: id(part),
            label: label.into(),
            content: crate::content::hash(f, &id(part)).unwrap(),
            properties: BTreeMap::new(),
            results: BTreeMap::new(),
            built_with: BuiltWith {
                ryucad: "0".into(),
                ryukei: "0".into(),
                commit: "c".into(),
                product: None,
            },
            released_by: crate::state::tests::by(),
            supersedes: None,
            note: None,
        });
        crate::state::tests::add(f, &r);
    }

    /// [`crate::structure::tests::two_projects`] with numbers (the
    /// library's bolt and this project's plate both `100`), item numbers,
    /// and the plate released as A.
    pub(crate) fn across() -> (BTreeMap<String, Vec<u8>>, crate::structure::Fixed) {
        let (mut ours, mut others) = crate::structure::tests::two_projects();
        let (lib, me) = (
            ProjectId::from_bytes([1; 16]),
            ProjectId::from_bytes([9; 16]),
        );
        let props = |f: &mut BTreeMap<String, Vec<u8>>, part: &str, v: Value| {
            let mut v = v;
            v["kind"] = json!("ryupdm.properties");
            v["format"] = json!(1);
            f.insert(
                format!("parts/{part}/properties.json"),
                canonical::to_string(&v).into_bytes(),
            );
        };
        props(
            &mut ours,
            "plate",
            json!({"number": "100", "name": "Plate"}),
        );
        released(&mut ours, &me, "plate", "A");
        with_items(
            &mut ours,
            "asm",
            json!({Id::foreign(&lib, &id("kit")).as_str(): 1}),
        );
        let theirs = others.0.get_mut(&lib).unwrap();
        props(theirs, "bolt", json!({"number": "100", "name": "Bolt"}));
        with_items(
            theirs,
            "kit",
            json!({"bolt": 1, Id::foreign(&me, &id("plate")).as_str(): 2}),
        );
        (ours, others)
    }

    fn read_across(
        f: &BTreeMap<String, Vec<u8>>,
        others: &mut crate::structure::Fixed,
        part: &str,
    ) -> Row {
        let project = Project::load_from(Path::new(""), f).unwrap();
        let mut cache = Cache::new();
        let mut r = Reader::new(f, &project, None, None, &mut cache).with_others(others);
        tree(&mut r, &id(part), &Rev::Working, None).unwrap()
    }

    #[test]
    fn a_bom_follows_other_projects_parts_into_their_files() {
        let (f, mut others) = across();
        let lib = ProjectId::from_bytes([1; 16]);
        let root = read_across(&f, &mut others, "asm");
        let kit = &root.children[0];
        assert_eq!(
            (kit.project(), kit.dependency.as_deref(), kit.item),
            (Some(&lib), Some("lib"), Some(1))
        );
        let lines: Vec<(String, Option<u32>, u64)> = kit
            .children
            .iter()
            .map(|c| (c.key().to_string(), c.item, c.count))
            .collect();
        assert_eq!(
            lines,
            [
                (Id::foreign(&lib, &id("bolt")).to_string(), Some(1), 2),
                ("plate".to_owned(), Some(2), 1),
            ]
        );
        assert!(problems(&root).is_empty(), "{:?}", problems(&root));
        let v = row_json(&root, &BTreeMap::new());
        assert_eq!(
            (
                &v["children"][0]["project"],
                &v["children"][0]["dependency"]
            ),
            (&json!(lib), &json!("lib"))
        );
        assert!(v["children"][0]["children"][1].get("project").is_none());
        // Flat: one number in two projects is two rows, this project's
        // first.
        let config = crate::config::Config::default();
        let rows = flat(&root, &config);
        let keys: Vec<(String, u64)> = rows
            .iter()
            .map(|f| (f.row.key().to_string(), f.total))
            .collect();
        assert_eq!(
            keys,
            [
                ("plate".to_owned(), 1),
                (Id::foreign(&lib, &id("bolt")).to_string(), 2)
            ]
        );
        // The CSV names each row's project, last.
        let csv = csv_flat(&rows, &config);
        let lines: Vec<&str> = csv.lines().collect();
        assert!(lines[0].ends_with(",description,project"), "{csv}");
        assert!(
            lines[1].ends_with(",100,Plate,plate,A,1,each,make,,,"),
            "{csv}"
        );
        assert!(lines[2].ends_with(",bolt,A,2,each,make,,,lib"), "{csv}");
        assert_eq!(
            columns(&config, true, false).last().unwrap(),
            PROJECT_COLUMN
        );
        assert!(
            csv_tree(&root, &config)
                .lines()
                .nth(1)
                .unwrap()
                .ends_with(",lib")
        );
        // Within one project nothing changes.
        assert!(
            !csv_flat(&flat(&read(&frame(), "frame", None), &config), &config)
                .lines()
                .next()
                .unwrap()
                .contains("project")
        );
    }

    #[test]
    fn a_diff_tells_a_part_from_another_projects_part_of_its_name() {
        let (f, mut others) = across();
        let config = crate::config::Config::default();
        let before = read_across(&f, &mut others, "asm");
        // This project's own bolt placed beside the library's kit.
        let mut g = f.clone();
        for (path, v) in files(&[("bolt", &[("b", block())])]) {
            if path.starts_with("parts/") {
                g.insert(path, v);
            }
        }
        let i = canonical::to_string(&{
            let mut v = instance("bolt", json!("working"));
            v["kind"] = json!("ryucad.feature");
            v["format"] = json!(4);
            v
        });
        g.insert("parts/asm/features/b.json".into(), i.into_bytes());
        let list = "parts/asm/part.json";
        let mut l: Value = serde_json::from_slice(&g[list]).unwrap();
        l["features"] = json!(["k", "b"]);
        g.insert(list.into(), canonical::to_string(&l).into_bytes());
        let after = read_across(&g, &mut others, "asm");
        let d = diff(Some(&before), Some(&after), &config);
        assert_eq!(
            d["summary"],
            json!({"added": 1, "removed": 0, "changed": 0}),
            "{d}"
        );
        assert_eq!(d["flat"]["added"][0]["part"], "bolt");
        assert!(d["flat"]["added"][0].get("project").is_none());
        // Two revisions of one part in two projects aren't mixed.
        assert!(
            findings(&after)
                .iter()
                .all(|f| f["code"] != "bom_mixed_revisions")
        );
    }

    fn line(r: &Row) -> String {
        format!("{} x{} {}", r.part, r.count, r.instances.join(","))
    }

    #[test]
    fn the_indented_bom_groups_each_parents_children() {
        let root = read(&frame(), "frame", None);
        let lines: Vec<String> = root.children.iter().map(line).collect();
        assert_eq!(
            lines,
            [
                "plate x1 base",
                "sub x2 s,row:1/s",
                "tube x2 t1,t2",
                "motor x1 m"
            ]
        );
        assert_eq!(line(&root.children[1].children[0]), "bolt x2 b1,b2");
        // The bought motor lists its bolt, marked as inside it.
        let motor = &root.children[3];
        assert!(motor.buy() && motor.is_leaf() && !motor.bought);
        assert!(motor.children[0].bought);
        // A depth stops the walk and says so.
        let shallow = read(&frame(), "frame", Some(1));
        assert!(shallow.children[1].truncated);
        assert!(shallow.children[1].children.is_empty());
        let v = row_json(&root, &BTreeMap::new());
        assert_eq!(
            v["children"][2]["quantity"],
            json!({"count": 2, "uom": "m", "value": 1.2, "text": "1.2 m"})
        );
        assert_eq!(v["children"][0]["properties"]["material"], "6061-T6");
        assert_eq!(v["children"][3]["children"][0]["bought"], true);
    }

    #[test]
    fn references_are_set_aside_with_their_totals() {
        let w = || json!("working");
        let mut f = files(&[
            ("can", &[("b", block())]),
            ("plate", &[("b", block())]),
            (
                "sub",
                &[("p", instance("plate", w())), ("c", instance("can", w()))],
            ),
            (
                "top",
                &[
                    ("s1", instance("sub", w())),
                    ("s2", instance("sub", w())),
                    ("c1", instance("can", w())),
                    ("c2", instance("can", w())),
                ],
            ),
        ]);
        f.insert(
            "parts/can/properties.json".into(),
            canonical::to_string(&json!({"format": 3, "kind": "ryupdm.properties",
                                         "role": "reference"}))
            .into_bytes(),
        );
        with_items(&mut f, "top", json!({"sub": 1, "can": 2}));
        with_items(&mut f, "sub", json!({"plate": 1, "can": 2}));
        let root = read(&f, "top", None);
        let kids =
            |r: &Row| -> Vec<String> { r.children.iter().map(|c| c.part.to_string()).collect() };
        assert_eq!(kids(&root), ["sub"]);
        assert_eq!(kids(&root.children[0]), ["plate"]);
        let totals = |l: Vec<Flat>| -> Vec<String> {
            l.iter()
                .map(|f| format!("{} {}", f.row.part, f.total))
                .collect()
        };
        assert_eq!(totals(references(&root)), ["can 4"]);
        assert_eq!(
            totals(flat(&root, &crate::config::Config::default())),
            ["plate 2"]
        );
        assert_eq!(
            references_json(&root),
            json!([{"part": "can", "rev": "working", "count": 4}])
        );
        assert!(findings(&root).is_empty());
        assert!(problems(&root).is_empty());
        // #1991: what an assembly bought whole holds isn't listed, but the
        // same part placed outside it is. Its own BOM lists none.
        let mut bought = f.clone();
        bought.insert(
            "parts/sub/properties.json".into(),
            canonical::to_string(&json!({"format": 3, "kind": "ryupdm.properties",
                                         "make_buy": "buy"}))
            .into_bytes(),
        );
        let root = read(&bought, "top", None);
        assert_eq!(totals(references(&root)), ["can 2"]);
        assert_eq!(
            totals(flat(&root, &crate::config::Config::default())),
            ["sub 2"]
        );
        assert!(references(&read(&bought, "sub", None)).is_empty());
        // A reference's own BOM is itself.
        assert_eq!(read(&f, "can", None).part.as_str(), "can");
        // #2261: where the project declares its own `role`, the same file
        // makes no reference: the can is a line again.
        f.insert(
            "ryupdm.json".into(),
            canonical::to_string(&json!({"format": 1, "kind": "ryupdm.config",
                                         "properties": {"role": {"type": "string"}}}))
            .into_bytes(),
        );
        let root = read(&f, "top", None);
        assert!(references(&root).is_empty());
        assert_eq!(
            totals(flat(&root, &crate::config::Config::read(&f).unwrap())),
            ["can 4", "plate 2"]
        );
    }

    #[test]
    fn the_flat_bom_totals_leaves_and_stops_at_bought_assemblies() {
        let root = read(&frame(), "frame", None);
        let rows: Vec<String> = flat(&root, &crate::config::Config::default())
            .iter()
            .map(|f| format!("{} {}", f.row.part, f.total))
            .collect();
        assert_eq!(rows, ["bolt 4", "plate 1", "tube 2", "motor 1"]);
        // A part's BOM is itself.
        let plate = read(&frame(), "plate", None);
        assert_eq!(flat(&plate, &crate::config::Config::default()).len(), 1);
        assert!(findings(&root).is_empty());
        assert!(problems(&root).is_empty());
    }

    #[test]
    fn what_cant_be_read_is_a_row_that_says_why() {
        let mut f = frame();
        // A missing part, a missing amount and a part placed at two
        // revisions.
        f.insert(
            "parts/frame/features/ghost.json".into(),
            canonical::to_string(&{
                let mut v = instance("ghost", json!("working"));
                v["format"] = json!(4);
                v["kind"] = json!("ryucad.feature");
                v
            })
            .into_bytes(),
        );
        f.insert(
            "parts/frame/part.json".into(),
            canonical::to_string(
                &json!({"features": ["base", "s", "row", "t1", "t2", "m", "ghost"],
                "format": 3, "kind": "ryucad.part", "part_kind": "assembly",
                "items": {"plate": 1, "sub": 2, "tube": 3, "motor": 4, "ghost": 5}}),
            )
            .into_bytes(),
        );
        f.insert(
            "parts/tube/properties.json".into(),
            canonical::to_string(&json!({"format": 1, "kind": "ryupdm.properties", "uom": "m"}))
                .into_bytes(),
        );
        let root = read(&f, "frame", None);
        let ghost = root.children.last().unwrap();
        assert_eq!(ghost.node.as_ref().unwrap_err().code, Code::NotFound);
        assert_eq!(problems(&root).len(), 1);
        let tube = &root.children[2];
        assert_eq!(quantity(tube, 2), json!({"count": 2, "uom": "m"}));
        let codes: Vec<Value> = findings(&root).iter().map(|f| f["code"].clone()).collect();
        assert_eq!(codes, [json!("bom_amount_missing")]);
    }

    #[test]
    fn an_assembly_that_places_itself_stops_there() {
        let w = || json!("working");
        let f = files(&[
            ("a", &[("b", instance("b", w()))]),
            ("b", &[("a", instance("a", w()))]),
        ]);
        let root = read(&f, "a", None);
        let b = &root.children[0];
        let back = &b.children[0];
        assert_eq!(back.node.as_ref().unwrap_err().code, Code::AssemblyCycle);
        assert!(back.children.is_empty());
    }

    #[test]
    fn a_component_rows_its_supplier_and_mpn_and_the_csv_gains_two_columns() {
        let w = || json!("working");
        let mut f = files(&[
            ("plate", &[("b", block())]),
            ("screw", &[("component", block())]),
            (
                "frame",
                &[("p", instance("plate", w())), ("s", instance("screw", w()))],
            ),
        ]);
        // The screw a component part, as ryucad writes one (format 34).
        f.insert(
            "parts/screw/features/component.json".into(),
            canonical::to_string(
                &json!({"format": 34, "kind": "ryucad.feature", "type": "component",
                "family": "socket_head_screw",
                "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                               "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"},
                "thread": {"standard": "iso_metric", "size": "M3"},
                "supplier": {"name": "JLCMC", "mpn": "EDLA-S1-M3-L8"}}),
            )
            .into_bytes(),
        );
        let config = crate::config::Config::default();
        let root = read(&f, "frame", None);
        let rows = flat(&root, &config);
        let screw = rows
            .iter()
            .find(|f| f.row.part.as_str() == "screw")
            .unwrap();
        let v = flat_json(screw, &BTreeMap::new());
        assert_eq!(v["supplier"], "JLCMC");
        assert_eq!(v["mpn"], "EDLA-S1-M3-L8");
        let plate = rows
            .iter()
            .find(|f| f.row.part.as_str() == "plate")
            .unwrap();
        assert!(flat_json(plate, &BTreeMap::new()).get("mpn").is_none());
        let csv = csv_flat(&rows, &config);
        let header = csv.lines().next().unwrap();
        assert!(header.ends_with(",description,supplier,mpn"), "{header}");
        assert!(
            csv.lines().any(|l| l.ends_with(",JLCMC,EDLA-S1-M3-L8")),
            "{csv}"
        );
        assert!(
            csv_tree(&root, &config)
                .lines()
                .next()
                .unwrap()
                .ends_with(",mpn")
        );
        assert_eq!(columns(&config, false, true).last().unwrap(), "mpn");
        // No component: the columns as they were.
        let plate = read(&f, "plate", None);
        assert!(
            !csv_tree(&plate, &config)
                .lines()
                .next()
                .unwrap()
                .contains("mpn")
        );
    }

    #[test]
    fn a_callers_columns_go_after_the_supplier_and_before_the_project() {
        let w = || json!("working");
        let mut f = files(&[
            ("plate", &[("b", block())]),
            ("screw", &[("component", block())]),
            (
                "frame",
                &[("p", instance("plate", w())), ("s", instance("screw", w()))],
            ),
        ]);
        f.insert(
            "parts/screw/features/component.json".into(),
            canonical::to_string(
                &json!({"format": 34, "kind": "ryucad.feature", "type": "component",
                "family": "socket_head_screw",
                "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                               "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"},
                "thread": {"standard": "iso_metric", "size": "M3"},
                "supplier": {"name": "JLCMC", "mpn": "EDLA-S1-M3-L8"}}),
            )
            .into_bytes(),
        );
        let config = crate::config::Config::default();
        let root = read(&f, "frame", None);
        let rows = flat(&root, &config);
        let cells = |r: &Row, n: u64| match sourced(r) {
            Some(_) => vec![n.to_string(), "x".to_owned()],
            None => vec![String::new(), String::new()],
        };
        let extra = Extra {
            columns: vec!["a".into(), "b".into()],
            cells: &cells,
        };
        let csv = csv_flat_with(&rows, &config, Some(&extra));
        assert!(
            csv.lines().next().unwrap().ends_with(",supplier,mpn,a,b"),
            "{csv}"
        );
        assert!(
            csv.lines().any(|l| l.ends_with(",JLCMC,EDLA-S1-M3-L8,1,x")),
            "{csv}"
        );
        assert!(
            csv.lines()
                .any(|l| l.contains(",plate,") && l.ends_with(",,,,")),
            "{csv}"
        );
        let tree = csv_tree_with(&root, &config, Some(&extra));
        assert!(tree.lines().next().unwrap().ends_with(",mpn,a,b"), "{tree}");
        let plain = columns(&config, false, true);
        assert_eq!(
            columns_with(&config, false, true, &extra.columns)[plain.len()..],
            ["a", "b"]
        );
        // Without one: every byte as it was.
        assert_eq!(
            csv_flat_with(&rows, &config, None),
            csv_flat(&rows, &config)
        );
        assert_eq!(
            csv_tree_with(&root, &config, None),
            csv_tree(&root, &config)
        );
    }

    #[test]
    fn csv_writes_every_row_with_its_level_and_quotes_what_it_must() {
        let mut f = frame();
        f.insert(
            "ryupdm.json".into(),
            canonical::to_string(&json!({"format": 1, "kind": "ryupdm.config",
                "properties": {"finish": {"type": "string"}}}))
            .into_bytes(),
        );
        f.insert(
            "parts/plate/properties.json".into(),
            canonical::to_string(&json!({"format": 1, "kind": "ryupdm.properties",
                "number": "200", "name": "Plate, \"thick\"", "finish": "anodized"}))
            .into_bytes(),
        );
        let config = crate::config::Config::read(&f).unwrap();
        let root = read(&f, "frame", None);
        let csv = csv_tree(&root, &config);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "level,item,number,name,part,revision,quantity,uom,make_buy,material,description,finish"
        );
        assert_eq!(
            lines[1],
            "1,1,200,\"Plate, \"\"thick\"\"\",plate,working,1,each,make,,,anodized"
        );
        assert_eq!(lines[2], "2,2,,,sub,working,2,each,make,,,");
        assert_eq!(lines[3], "2.1,1,100,Bolt,bolt,working,2,each,buy,,,");
        assert_eq!(lines[4], "3,3,300,,tube,working,1.2,m,make,,,");
        assert_eq!(lines.len(), 7);
        let flat = csv_flat(&flat(&root, &config), &config);
        assert_eq!(
            flat.lines().nth(1),
            Some(",1,100,Bolt,bolt,working,4,each,buy,,,")
        );
        assert!(csv.ends_with('\n') && !csv.contains('\r'));
        // tree_lines_depths_follow_the_level_path: a line's depth is its
        // level's count of dots plus one.
        let (_, lines) = tree_table(&root, &config, None);
        assert_eq!(lines.len(), 6);
        for (depth, cells) in &lines {
            assert_eq!(*depth, cells[0].matches('.').count() + 1, "{cells:?}");
        }
        assert_eq!(lines[2].0, 2);
    }

    #[test]
    fn a_diff_lists_rows_added_removed_and_changed() {
        let config = crate::config::Config::default();
        let a = frame();
        let before = read(&a, "frame", None);
        assert_eq!(
            diff(Some(&before), Some(&before), &config)["summary"],
            json!({"added": 0, "removed": 0, "changed": 0})
        );
        let mut b = a.clone();
        // Two more bolts in sub, the plate renamed, the tube gone.
        let mut put = |p: &str, v: Value| {
            b.insert(p.to_owned(), canonical::to_string(&v).into_bytes());
        };
        let mut b3 = instance("bolt", json!("working"));
        b3["format"] = json!(4);
        b3["kind"] = json!("ryucad.feature");
        put("parts/sub/features/b3.json", b3);
        put(
            "parts/sub/part.json",
            json!({"features": ["b1", "b2", "b3"], "format": 3, "kind": "ryucad.part",
                   "part_kind": "assembly", "items": {"bolt": 1}}),
        );
        put(
            "parts/plate/properties.json",
            json!({"format": 1, "kind": "ryupdm.properties", "number": "200",
                   "name": "Base plate", "material": "6061-T6"}),
        );
        put(
            "parts/frame/part.json",
            json!({"features": ["base", "s", "row", "m"], "format": 3,
                   "kind": "ryucad.part", "part_kind": "assembly",
                   "items": {"plate": 1, "sub": 2, "motor": 4}}),
        );
        let after = read(&b, "frame", None);
        let d = diff(Some(&before), Some(&after), &config);
        assert_eq!(
            d["summary"],
            json!({"added": 0, "removed": 1, "changed": 2})
        );
        assert_eq!(d["flat"]["removed"][0]["part"], "tube");
        let changed = &d["flat"]["changed"];
        assert_eq!(changed[0]["part"], "bolt");
        assert_eq!(changed[0]["quantity"]["from"]["count"], 4);
        assert_eq!(changed[0]["quantity"]["to"]["count"], 6);
        assert_eq!(
            changed[1]["properties"],
            json!({"name": {"from": "Plate", "to": "Base plate", "revising": false}})
        );
        // Where it sits: frame lost its tubes, sub gained a bolt.
        let tree: Vec<&Value> = d["tree"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| &t["part"])
            .collect();
        assert_eq!(tree, [&json!("frame"), &json!("sub")]);
        assert_eq!(
            d["tree"][1]["children"]["changed"][0]["quantity"]["to"]["count"],
            3
        );
        // From nothing, everything is added.
        let d = diff(None, Some(&after), &config);
        assert_eq!(d["summary"]["added"], 3);
        assert_eq!(d["assemblies"]["added"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn revisions_sort_and_pair_in_label_order_not_as_text() {
        // As text, 10 sorts before 9; in the numeric scheme it comes after.
        let at = |labels: [&str; 2]| {
            files(&[
                ("bolt", &[("b", block())]),
                (
                    "frame",
                    &[
                        ("b1", instance("bolt", json!({"label": labels[0]}))),
                        ("b2", instance("bolt", json!({"label": labels[1]}))),
                    ],
                ),
            ])
        };
        let numeric = |mut f: BTreeMap<String, Vec<u8>>| {
            f.insert(
                "ryupdm.json".into(),
                canonical::to_string(
                    &json!({"format": 1, "kind": "ryupdm.config", "revisions": "numeric"}),
                )
                .into_bytes(),
            );
            f
        };
        let (a, b) = (numeric(at(["10", "9"])), numeric(at(["12", "11"])));
        let config = crate::config::Config::read(&a).unwrap();
        let before = read(&a, "frame", None);
        let revs: Vec<String> = flat(&before, &config)
            .iter()
            .map(|f| f.row.rev.text())
            .collect();
        assert_eq!(
            revs,
            [
                Rev::Label("9".into()).text(),
                Rev::Label("10".into()).text()
            ]
        );
        // Neither side's revisions match: 9 pairs with 11, 10 with 12.
        let after = read(&b, "frame", None);
        let d = diff(Some(&before), Some(&after), &config);
        let pairs: Vec<(Value, Value)> = d["flat"]["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["rev"]["from"].clone(), c["rev"]["to"].clone()))
            .collect();
        assert_eq!(
            pairs,
            [
                (json!({"label": "9"}), json!({"label": "11"})),
                (json!({"label": "10"}), json!({"label": "12"})),
            ]
        );
        assert_eq!(rev_order(Scheme::Letters, &Rev::Label("AA".into())).1, 21);
        assert!(
            rev_order(Scheme::Letters, &Rev::Label("B".into()))
                < rev_order(Scheme::Letters, &Rev::Label("AA".into()))
        );
    }

    #[test]
    fn rows_carry_their_item_numbers_into_json_csv_and_diffs() {
        let mut f = frame();
        // Numbers that aren't the rows' places; the motor has none.
        with_items(&mut f, "frame", json!({"plate": 10, "sub": 20, "tube": 30}));
        with_items(&mut f, "sub", json!({"bolt": 5}));
        with_items(&mut f, "motor", json!({"bolt": 7}));
        let config = crate::config::Config::default();
        let root = read(&f, "frame", None);
        let v = row_json(&root, &BTreeMap::new());
        assert!(v.get("item").is_none());
        assert_eq!(v["children"][1]["item"], 20);
        assert!(v["children"][3].get("item").is_none());
        let csv = csv_tree(&root, &config);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[1],
            "10,10,200,Plate,plate,working,1,each,make,6061-T6,"
        );
        assert_eq!(lines[3], "20.5,5,100,Bolt,bolt,working,2,each,buy,,");
        // The motor, fourth and unnumbered, keeps its place; its bolt has 7.
        assert_eq!(lines[5], "4,,400,,motor,working,1,each,buy,,");
        assert_eq!(lines[6], "4.7,7,100,Bolt,bolt,working,1,each,buy,,");
        // Flat: the bolt is 5 in sub, which the motor (bought) hides.
        let rows = flat(&root, &config);
        let bolt = flat_json(&rows[0], &BTreeMap::new());
        assert_eq!(
            bolt["items"],
            json!([{"assembly": "sub", "rev": "working", "item": 5}])
        );
        assert_eq!(
            csv_flat(&rows, &config).lines().nth(1),
            Some(",5,100,Bolt,bolt,working,4,each,buy,,")
        );
        // Renumbered: the diff says which number each row had.
        let mut g = f.clone();
        with_items(&mut g, "frame", json!({"plate": 11, "sub": 20, "tube": 30}));
        with_items(&mut g, "sub", json!({"bolt": 6}));
        let d = diff(Some(&root), Some(&read(&g, "frame", None)), &config);
        assert_eq!(d["summary"]["changed"], 2, "{d}");
        assert_eq!(
            d["flat"]["changed"][0]["items"],
            json!({"from": [{"assembly": "sub", "rev": "working", "item": 5}],
                   "to": [{"assembly": "sub", "rev": "working", "item": 6}]})
        );
        assert_eq!(
            d["flat"]["changed"][1]["items"]["to"],
            json!([{"assembly": "frame", "rev": "working", "item": 11}])
        );
        let tree = &d["tree"];
        assert_eq!(tree[0]["part"], "frame");
        assert_eq!(
            tree[0]["children"]["changed"][0]["item"],
            json!({"from": 10, "to": 11})
        );
        assert_eq!(
            tree[1]["children"]["changed"][0]["item"],
            json!({"from": 5, "to": 6})
        );
    }

    #[test]
    fn a_working_assemblys_item_faults_are_findings() {
        let mut f = frame();
        with_items(
            &mut f,
            "frame",
            json!({"plate": 1, "sub": 1, "tube": 2, "gone": 9}),
        );
        with_items(&mut f, "sub", json!({"bolt": 1}));
        let root = read(&f, "frame", None);
        let found: Vec<(Value, Value, Value)> = findings(&root)
            .iter()
            .map(|f| (f["code"].clone(), f["part"].clone(), f["severity"].clone()))
            .collect();
        assert_eq!(
            found,
            [
                (json!("bom_item_missing"), json!("frame"), json!("warning")),
                (json!("bom_item_duplicate"), json!("frame"), json!("error")),
                (json!("bom_item_unused"), json!("frame"), json!("warning")),
            ]
        );
        assert_eq!(findings(&root)[1]["item"], 1);
        assert_eq!(findings(&root)[0]["parts"], json!(["motor"]));
    }
}
