//! Change requests (design 1063): a GitHub issue carrying the label
//! [`LABEL`], asking for a change to items or documents. This module is
//! the issue form ryuplm writes, the reader of the body GitHub makes of
//! it, how the references it names are resolved, and the writer of such
//! a body. Text and catalogue lookups only: no network, no Git. The
//! hosted service runs this reader and never parses a body itself.

use crate::eco::{Category, Priority};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::load::Catalogue;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The label that makes an issue a change request (question 1454).
pub const LABEL: &str = "change-request";
/// Where the form lives, from the repository's root.
pub const TEMPLATE: &str = ".github/ISSUE_TEMPLATE/change-request.yml";
/// GitHub's own limit on an issue's body, in characters.
pub const MAX_BODY: usize = 65_536;
/// The most references read from one body.
pub const MAX_REFS: usize = 1_000;
/// What GitHub writes for a field left empty.
const EMPTY: &str = "_No response_";

/// `word` with its first letter a capital: how the form shows a choice.
fn capital(word: &str) -> String {
    let mut c = word.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// The issue form, `.github/ISSUE_TEMPLATE/change-request.yml`: the
/// items, a reason and a priority in the ECO's words, and a description.
/// GitHub writes its answers into the issue's body as `### <Label>`
/// sections, which [`parse`] reads.
pub fn template() -> String {
    let options = |words: Vec<&str>| -> String {
        words
            .iter()
            .map(|w| format!("        - {}\n", capital(w)))
            .collect()
    };
    let reasons = options(Category::ALL.iter().map(|c| c.as_str()).collect());
    let priorities = options(Priority::ALL.iter().map(|p| p.as_str()).collect());
    format!(
        "name: Change request\n\
         description: Ask for a change to items or documents (ryuplm)\n\
         labels: [\"{LABEL}\"]\n\
         body:\n\
         \x20 - type: textarea\n\
         \x20   id: items\n\
         \x20   attributes:\n\
         \x20     label: Items\n\
         \x20     description: \"One a line: part numbers, item/<id>, document/<id> or links to item pages.\"\n\
         \x20   validations:\n\
         \x20     required: true\n\
         \x20 - type: dropdown\n\
         \x20   id: reason\n\
         \x20   attributes:\n\
         \x20     label: Reason\n\
         \x20     options:\n\
         {reasons}\
         \x20 - type: dropdown\n\
         \x20   id: priority\n\
         \x20   attributes:\n\
         \x20     label: Priority\n\
         \x20     options:\n\
         {priorities}\
         \x20 - type: textarea\n\
         \x20   id: description\n\
         \x20   attributes:\n\
         \x20     label: Description\n\
         \x20     description: What should change, and why.\n"
    )
}

/// A body as read: its fields, and the references it names (Task 4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Body {
    pub reason: Option<Category>,
    pub priority: Option<Priority>,
    /// Everything that is no field, trimmed.
    pub description: String,
    /// The references, each once, in the order met.
    pub refs: Vec<Named>,
    /// What was set aside: a choice outside its list.
    pub notes: Vec<String>,
    /// The body was cut at [`MAX_BODY`], or its references at [`MAX_REFS`].
    pub truncated: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Items,
    Reason,
    Priority,
    Text,
}

/// The first line of a choice's section that holds anything, unless it is
/// GitHub's empty answer.
fn chosen<'a>(lines: &[&'a str]) -> Option<&'a str> {
    lines
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .filter(|l| *l != EMPTY)
}

/// Reads a body: never an error. `### Items`, `### Reason` and
/// `### Priority` are fields, their names compared without case; a
/// `### Description` heading is dropped and its text kept; every other
/// section, heading and all, and text before the first, is description.
pub fn parse(body: &str) -> Body {
    let mut out = Body::default();
    let cut: String;
    let text = if body.chars().count() > MAX_BODY {
        out.truncated = true;
        cut = body.chars().take(MAX_BODY).collect();
        cut.as_str()
    } else {
        body
    };
    let (mut items, mut reason, mut priority, mut words) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut at = Section::Text;
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("### ") {
            at = match h.trim().to_ascii_lowercase().as_str() {
                "items" => Section::Items,
                "reason" => Section::Reason,
                "priority" => Section::Priority,
                "description" => Section::Text,
                _ => {
                    words.push(line);
                    Section::Text
                }
            };
            continue;
        }
        match at {
            Section::Items => items.push(line),
            Section::Reason => reason.push(line),
            Section::Priority => priority.push(line),
            Section::Text => words.push(line),
        }
    }
    if let Some(r) = chosen(&reason) {
        out.reason = Category::parse(&r.to_ascii_lowercase());
        if out.reason.is_none() {
            out.notes
                .push(format!("reason {r:?} is none of {}", Category::list()));
        }
    }
    if let Some(p) = chosen(&priority) {
        out.priority = Priority::parse(&p.to_ascii_lowercase());
        if out.priority.is_none() {
            out.notes
                .push(format!("priority {p:?} is none of {}", Priority::list()));
        }
    }
    let description = words.join("\n");
    let description = description.trim();
    if description != EMPTY {
        out.description = description.to_owned();
    }
    references(&items, &words, &mut out);
    out
}

/// What a reference names: an item or a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Item,
    Document,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Item => "item",
            Kind::Document => "document",
        }
    }
}

/// One reference: its text, and the part it names outright when it is
/// `item/<id>`, `document/<id>` or a link to a hosted page. Any other
/// line of Items is a number (or a bare ID), resolved in [`Index`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub as_written: String,
    pub exact: Option<(Kind, Id)>,
}

/// The part `word` names outright: `item/<id>` (an item's line names its
/// item), `document/<id>`, or an http(s) link whose path ends
/// `/items/<id>` or `/documents/<id>`.
fn exact(word: &str) -> Option<(Kind, Id)> {
    if word.starts_with("http://") || word.starts_with("https://") {
        let path = word.split(['?', '#']).next()?.trim_end_matches('/');
        let mut back = path.rsplit('/');
        let (id, folder) = (back.next()?, back.next()?);
        let k = match folder {
            "items" => Kind::Item,
            "documents" => Kind::Document,
            _ => return None,
        };
        return part(k, id);
    }
    let mut parts = word.split('/');
    let (head, id) = (parts.next()?, parts.next()?);
    let k = match head {
        "item" => Kind::Item,
        "document" => Kind::Document,
        _ => return None,
    };
    part(k, id)
}

/// `id` as a `k`'s, when it has the form of the IDs ryuplm makes.
fn part(k: Kind, id: &str) -> Option<(Kind, Id)> {
    crate::ids::generated(id)
        .then(|| Id::parse(id, k.as_str()).ok())
        .flatten()
        .map(|id| (k, id))
}

/// The outright references in a line of prose, in order.
fn scan(line: &str) -> Vec<Named> {
    line.split(|c: char| c.is_whitespace() || "()<>[]{},;\"'`".contains(c))
        .map(|w| w.trim_end_matches(['.', ':', '!']))
        .filter(|w| !w.is_empty())
        .filter_map(|w| {
            exact(w).map(|e| Named {
                as_written: w.to_owned(),
                exact: Some(e),
            })
        })
        .collect()
}

/// Gathers the references: each line of Items is one (a list marker
/// dropped; a line holding outright references gives those), and the
/// outright ones anywhere else. Each text once, each outright part once.
fn references(items: &[&str], words: &[&str], out: &mut Body) {
    let mut found: Vec<Named> = Vec::new();
    for line in items {
        let line = line.trim();
        let line = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line)
            .trim();
        if line.is_empty() || line == EMPTY {
            continue;
        }
        let outright = scan(line);
        if outright.is_empty() {
            found.push(Named {
                as_written: line.to_owned(),
                exact: None,
            });
        } else {
            found.extend(outright);
        }
    }
    for line in words {
        found.extend(scan(line));
    }
    for n in found {
        let seen = out
            .refs
            .iter()
            .any(|r| r.as_written == n.as_written || (n.exact.is_some() && r.exact == n.exact));
        if seen {
            continue;
        }
        if out.refs.len() == MAX_REFS {
            out.truncated = true;
            break;
        }
        out.refs.push(n);
    }
}

/// A part a reference names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub id: Id,
    pub number: String,
    /// An item's name ("" without one), a document's title.
    pub name: String,
    /// The catalogue's project ID.
    pub catalogue: String,
}

impl Found {
    fn json(&self) -> Value {
        json!({"kind": self.kind.as_str(), "id": self.id, "number": self.number,
               "name": self.name, "catalogue": self.catalogue})
    }
}

/// What a reference resolves to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Names {
    One(Found),
    /// It names nothing in any catalogue asked.
    Unknown,
    /// Several at the tier it first matched, in catalogue then ID order.
    Ambiguous(Vec<Found>),
}

#[derive(Clone, Copy)]
struct Hit<'a> {
    own: bool,
    kind: Kind,
    id: &'a Id,
    cat: &'a Catalogue,
}

/// The catalogues a body's references are resolved in, read once: by ID,
/// by live number and by previous number (design 1063, Resolving
/// references). `own` are the catalogues of the request's own
/// repository, looked in first at every tier; `rest` the others.
pub struct Index<'a> {
    ids: HashMap<&'a str, Vec<Hit<'a>>>,
    live: HashMap<&'a str, Vec<Hit<'a>>>,
    previous: HashMap<&'a str, Vec<Hit<'a>>>,
}

impl<'a> Index<'a> {
    pub fn new(own: &[&'a Catalogue], rest: &[&'a Catalogue]) -> Index<'a> {
        let mut ix = Index {
            ids: HashMap::new(),
            live: HashMap::new(),
            previous: HashMap::new(),
        };
        let groups = own
            .iter()
            .map(|c| (true, *c))
            .chain(rest.iter().map(|c| (false, *c)));
        for (own, cat) in groups {
            for (id, i) in &cat.items {
                let hit = Hit {
                    own,
                    kind: Kind::Item,
                    id,
                    cat,
                };
                ix.ids.entry(id.as_str()).or_default().push(hit);
                ix.live.entry(i.number.as_str()).or_default().push(hit);
                for p in &i.previous_numbers {
                    ix.previous.entry(p.as_str()).or_default().push(hit);
                }
            }
            for (id, d) in &cat.documents {
                let hit = Hit {
                    own,
                    kind: Kind::Document,
                    id,
                    cat,
                };
                ix.ids.entry(id.as_str()).or_default().push(hit);
                ix.live.entry(d.number.as_str()).or_default().push(hit);
                for p in &d.previous_numbers {
                    ix.previous.entry(p.as_str()).or_default().push(hit);
                }
            }
        }
        ix
    }

    fn found(h: &Hit) -> Found {
        let (number, name) = match h.kind {
            Kind::Item => {
                let i = &h.cat.items[h.id];
                (i.number.clone(), i.name.clone().unwrap_or_default())
            }
            Kind::Document => {
                let d = &h.cat.documents[h.id];
                (d.number.clone(), d.title.clone())
            }
        };
        Found {
            kind: h.kind,
            id: h.id.clone(),
            number,
            name,
            catalogue: h.cat.manifest.project.to_string(),
        }
    }

    /// One tier: the own catalogues' hits if there are any, else the rest's.
    fn tier(hits: Option<&Vec<Hit>>, kind: Option<Kind>) -> Option<Names> {
        let hits: Vec<&Hit> = hits?
            .iter()
            .filter(|h| kind.is_none_or(|k| k == h.kind))
            .collect();
        for own in [true, false] {
            let mut group: Vec<Found> = hits
                .iter()
                .filter(|h| h.own == own)
                .map(|h| Self::found(h))
                .collect();
            // A number an item both holds and once held counts once.
            group.sort_by(|a, b| (&a.catalogue, a.kind, &a.id).cmp(&(&b.catalogue, b.kind, &b.id)));
            group.dedup();
            match group.len() {
                0 => continue,
                1 => return group.pop().map(Names::One),
                _ => return Some(Names::Ambiguous(group)),
            }
        }
        None
    }

    /// The part `n` names: by ID, else by live number, else by a previous
    /// number; at each tier the own catalogues before the rest.
    pub fn resolve(&self, n: &Named) -> Names {
        if let Some((kind, id)) = &n.exact {
            return Self::tier(self.ids.get(id.as_str()), Some(*kind)).unwrap_or(Names::Unknown);
        }
        let s = n.as_written.as_str();
        Self::tier(self.ids.get(s), None)
            .or_else(|| Self::tier(self.live.get(s), None))
            .or_else(|| Self::tier(self.previous.get(s), None))
            .unwrap_or(Names::Unknown)
    }
}

/// `request read`'s answer (`schema: 1`). `input` is gh's issue JSON
/// (`gh issue view N --json number,title,body,labels,state,stateReason,url`),
/// or with `bare` a body alone. With no catalogue at all the references
/// are listed as written, unresolved. Refused only when `input` is no
/// issue; a body is never an error.
pub fn read(input: &str, bare: bool, own: &[&Catalogue], rest: &[&Catalogue]) -> Result<Value> {
    let mut out = json!({"schema": crate::OUTPUT_SCHEMA});
    let body: String = if bare {
        input.to_owned()
    } else {
        let no = |what: &str| {
            Error::new(
                Code::InvalidParam,
                format!("{what}: give gh's issue JSON (gh issue view N --json number,title,body,labels,url), or a bare body with --body"),
            )
            .with("param", "input")
        };
        let v: Value = serde_json::from_str(input).map_err(|_| no("not JSON"))?;
        let o = v.as_object().ok_or_else(|| no("not an issue"))?;
        for key in ["number", "title", "url", "state"] {
            if let Some(x) = o.get(key).filter(|x| x.is_u64() || x.is_string()) {
                out[key] = x.clone();
            }
        }
        if let Some(n) = o.get("number").and_then(Value::as_u64) {
            out["closes"] = json!(format!("#{n}"));
        }
        if let Some(labels) = o.get("labels").and_then(Value::as_array) {
            out["labelled"] = json!(labels.iter().any(|l| l["name"] == LABEL || l == LABEL));
        }
        match o.get("body") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return Err(no("its body is no text")),
        }
    };
    let b = parse(&body);
    if let Some(r) = b.reason {
        out["reason"] = json!(r.as_str());
    }
    if let Some(p) = b.priority {
        out["priority"] = json!(p.as_str());
    }
    out["description"] = json!(b.description);
    let mut parts: Vec<Value> = Vec::new();
    if own.is_empty() && rest.is_empty() {
        for n in &b.refs {
            let mut p = json!({"as_written": n.as_written});
            if let Some((k, id)) = &n.exact {
                p["kind"] = json!(k.as_str());
                p["id"] = json!(id);
            }
            parts.push(p);
        }
    } else {
        let ix = Index::new(own, rest);
        let mut seen: Vec<Found> = Vec::new();
        for n in &b.refs {
            match ix.resolve(n) {
                Names::One(f) => {
                    if seen.contains(&f) {
                        continue;
                    }
                    let mut p = f.json();
                    p["as_written"] = json!(n.as_written);
                    parts.push(p);
                    seen.push(f);
                }
                Names::Unknown => parts.push(json!({"as_written": n.as_written, "unknown": true})),
                Names::Ambiguous(all) => parts.push(json!({
                    "as_written": n.as_written,
                    "ambiguous": all.iter().map(Found::json).collect::<Vec<_>>(),
                })),
            }
        }
    }
    out["parts"] = json!(parts);
    out["notes"] = json!(b.notes);
    out["truncated"] = json!(b.truncated);
    Ok(out)
}

/// `request write`'s answer: a body as the form writes it, for
/// `gh issue create --label change-request --body-file`. Each part is an
/// item or document of `cat`, by ID or number, written by its number
/// when that reads back as the same part and as `item/<id>` or
/// `document/<id>` otherwise. It files nothing.
pub fn write(
    cat: &Catalogue,
    parts: &[String],
    reason: Option<&str>,
    priority: Option<&str>,
    description: Option<&str>,
) -> Result<Value> {
    if parts.is_empty() {
        return Err(Error::new(
            Code::Usage,
            "a change request names at least one item or document: --item",
        ));
    }
    let bad = |param: &str, list: String| {
        Error::new(Code::InvalidParam, format!("{param} is one of {list}")).with("param", param)
    };
    let reason = match reason {
        Some(r) => Some(Category::parse(r).ok_or_else(|| bad("reason", Category::list()))?),
        None => None,
    };
    let priority = match priority {
        Some(p) => Some(Priority::parse(p).ok_or_else(|| bad("priority", Priority::list()))?),
        None => None,
    };
    let ix = Index::new(&[cat], &[]);
    let mut lines: Vec<String> = Vec::new();
    for p in parts {
        let (kind, id) = match cat.find(p) {
            Ok(id) => (Kind::Item, id),
            Err(e) if e.code == Code::AmbiguousRef => return Err(e),
            Err(e) => (
                Kind::Document,
                crate::load::or_missing(cat.find_document(p), |_| Err(e))?,
            ),
        };
        let number = match kind {
            Kind::Item => cat.items[&id].number.clone(),
            Kind::Document => cat.documents[&id].number.clone(),
        };
        let by_number = Named {
            as_written: number.clone(),
            exact: None,
        };
        let reads_back =
            matches!(ix.resolve(&by_number), Names::One(f) if f.kind == kind && f.id == id);
        // A number that would read as a section or as empty is written by ID.
        let plain = number.trim() == number
            && !number.starts_with('#')
            && number != EMPTY
            && !number.starts_with("- ")
            && !number.starts_with("* ")
            && scan(&number).is_empty();
        let line = if reads_back && plain {
            number
        } else {
            format!("{}/{id}", kind.as_str())
        };
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    // A heading of the form's own in the description would read as the field.
    let heads_a_field = |l: &str| {
        l.strip_prefix("### ").is_some_and(|h| {
            matches!(
                h.trim().to_ascii_lowercase().as_str(),
                "items" | "reason" | "priority"
            )
        })
    };
    if description.is_some_and(|d| d.lines().any(heads_a_field)) {
        return Err(Error::new(
            Code::InvalidParam,
            "a description can't hold a `### Items`, `### Reason` or `### Priority` heading",
        )
        .with("param", "description"));
    }
    let choice = |w: Option<&str>| w.map_or(EMPTY.to_owned(), capital);
    let description = description
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .unwrap_or(EMPTY);
    let body = format!(
        "### Items\n\n{}\n\n### Reason\n\n{}\n\n### Priority\n\n{}\n\n### Description\n\n{}\n",
        lines.join("\n"),
        choice(reason.map(|r| r.as_str())),
        choice(priority.map(|p| p.as_str())),
        description,
    );
    Ok(json!({"schema": crate::OUTPUT_SCHEMA, "label": LABEL, "body": body}))
}

/// What an ECO takes from a request.
#[derive(Clone, Debug)]
pub struct ForEco {
    pub fields: crate::ecos::New,
    /// The issue, as `closes` writes it.
    pub closes: String,
    /// The request's parts, for the answer: where to start.
    pub parts: Value,
}

/// Reads `v` as a request for `eco create --request`: gh's issue JSON
/// (read here against `own`), `request read`'s answer, or the service's
/// (`{request: {...}}`), each bare or in the CLI's `{ok, result}`
/// envelope. `fields` win over the request's.
pub fn for_eco(v: &Value, mut fields: crate::ecos::New, own: &[&Catalogue]) -> Result<ForEco> {
    let no = |why: &str| {
        Error::new(Code::InvalidParam, format!("--request: {why}")).with("param", "request")
    };
    let mut v = v;
    if v.get("ok").is_some() && v.get("result").is_some() {
        v = &v["result"];
    }
    if v.get("request").is_some_and(Value::is_object) {
        v = &v["request"];
    }
    if !v.is_object() {
        return Err(no(
            "not a request: gh's issue JSON, `request read`'s answer or `review request`'s",
        ));
    }
    let read_here;
    if v.get("body").is_some() && v.get("description").is_none() {
        read_here = read(&v.to_string(), false, own, &[])?;
        v = &read_here;
    }
    let closes = v["closes"]
        .as_str()
        .filter(|c| crate::eco::issue_ok(c))
        .ok_or_else(|| no("it names no issue (gh's JSON needs `number`)"))?
        .to_owned();
    if fields.title.is_none() {
        // GitHub allows 256 characters; an ECO's title 200.
        fields.title = v["title"]
            .as_str()
            .map(|t| t.trim().chars().take(200).collect::<String>())
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
    }
    if fields.reason_category.is_none() {
        fields.reason_category = v["reason"].as_str().map(str::to_owned);
    }
    if fields.priority.is_none() {
        fields.priority = v["priority"].as_str().map(str::to_owned);
    }
    Ok(ForEco {
        fields,
        closes,
        parts: v.get("parts").cloned().unwrap_or_else(|| json!([])),
    })
}

/// Puts the form at the root of the repository holding `here` (the
/// nearest folder above with a `.git`). `false` when the same text is
/// already there; `request_template_differs` when another file is,
/// unless `force`.
pub fn write_template(here: &std::path::Path, force: bool) -> Result<bool> {
    let top = here
        .ancestors()
        .find(|d| d.join(".git").exists())
        .ok_or_else(|| {
            Error::new(
                Code::NotAGitRepo,
                format!(
                    "{} is in no Git repository: the form goes at a repository's root",
                    here.display()
                ),
            )
            .with("path", here)
        })?;
    let at = top.join(TEMPLATE);
    let text = template();
    match std::fs::read_to_string(&at) {
        // A checkout may have given it CRLF line ends.
        Ok(old) if old.replace("\r\n", "\n") == text => return Ok(false),
        Ok(_) if !force => {
            return Err(Error::new(
                Code::RequestTemplateDiffers,
                format!("{TEMPLATE} is there and differs; --force replaces it"),
            )
            .with("path", TEMPLATE));
        }
        _ => {}
    }
    if let Some(dir) = at.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
    }
    crate::source::write_atomic(&at, text)?;
    Ok(true)
}

/// `change_request.read` in a session: this catalogue first, then the
/// catalogues `within` names (folders holding `ryuplm.json`, relative
/// ones from the catalogue's root).
pub fn answer(
    session: &mut crate::session::Session,
    input: &str,
    bare: bool,
    within: &[String],
) -> Result<Value> {
    let mut rest: Vec<Catalogue> = Vec::new();
    for dir in within {
        let at = session.root().join(dir);
        rest.push(Catalogue::load(&crate::source::Folder(&at))?);
    }
    let rest: Vec<&Catalogue> = rest.iter().collect();
    read(input, bare, &[session.catalogue()], &rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_names_the_ecos_words() {
        let t = template();
        assert!(t.starts_with("name: Change request\n"), "{t}");
        assert!(t.contains("labels: [\"change-request\"]\n"), "{t}");
        for label in ["Items", "Reason", "Priority", "Description"] {
            assert!(
                t.contains(&format!("      label: {label}\n")),
                "{label}: {t}"
            );
        }
        for c in crate::eco::Category::ALL {
            assert!(
                t.contains(&format!("        - {}\n", capital(c.as_str()))),
                "{c:?}"
            );
        }
        for p in crate::eco::Priority::ALL {
            assert!(
                t.contains(&format!("        - {}\n", capital(p.as_str()))),
                "{p:?}"
            );
        }
        assert!(t.ends_with('\n') && !t.contains('\r') && !t.contains('\t'));
        // The same bytes every time.
        assert_eq!(t, template());
    }

    const FORM: &str = "### Items\n\nBRK-1\nitem/k3v9q2m8x4c1p\n\n### Reason\n\nDefect\n\n### Priority\n\nHigh\n\n### Description\n\nThe bracket cracks at the bend.\n\nSeen on three units.";

    #[test]
    fn a_forms_body_is_read_by_section() {
        let b = parse(FORM);
        assert_eq!(b.reason, Some(Category::Defect));
        assert_eq!(b.priority, Some(Priority::High));
        assert_eq!(
            b.description,
            "The bracket cracks at the bend.\n\nSeen on three units."
        );
        assert!(b.notes.is_empty() && !b.truncated);
    }

    #[test]
    fn headings_ignore_case_and_empty_choices_are_absent() {
        let b = parse(
            "### ITEMS\n\nA-1\n\n### reason\n\n_No response_\n\n### Priority\n\n\n### Description\n\n_No response_",
        );
        assert_eq!(
            (b.reason, b.priority, b.description.as_str()),
            (None, None, "")
        );
        assert!(b.notes.is_empty());
    }

    #[test]
    fn a_choice_outside_the_lists_is_absent_with_a_note() {
        let b = parse("### Reason\n\nBecause\n\n### Priority\n\nURGENT");
        assert_eq!((b.reason, b.priority), (None, None));
        assert_eq!(b.notes.len(), 2);
        assert!(
            b.notes[0].contains("Because") && b.notes[0].contains("defect"),
            "{:?}",
            b.notes
        );
        assert!(
            b.notes[1].contains("URGENT") && b.notes[1].contains("critical"),
            "{:?}",
            b.notes
        );
    }

    #[test]
    fn text_outside_the_fields_is_the_description() {
        let b = parse("Hello.\n\n### Steps\n\n1. Bend it\n\n### Priority\n\nlow\n\nand more");
        assert_eq!(b.priority, Some(Priority::Low));
        assert_eq!(b.description, "Hello.\n\n### Steps\n\n1. Bend it");
        let plain = parse("just words");
        assert_eq!(plain.description, "just words");
        assert_eq!(parse("").description, "");
    }

    #[test]
    fn a_body_past_githubs_limit_is_cut() {
        let long = "x".repeat(MAX_BODY + 10);
        let b = parse(&long);
        assert!(b.truncated);
        assert_eq!(b.description.chars().count(), MAX_BODY);
        assert!(!parse(&"é".repeat(MAX_BODY)).truncated);
    }

    fn written(b: &Body) -> Vec<&str> {
        b.refs.iter().map(|r| r.as_written.as_str()).collect()
    }

    #[test]
    fn each_line_of_items_is_a_reference() {
        let b =
            parse("### Items\n\nBRK-1\n- SCR 4x10\n* item/k3v9q2m8x4c1p\n\n_No response_\nBRK-1\n");
        assert_eq!(written(&b), ["BRK-1", "SCR 4x10", "item/k3v9q2m8x4c1p"]);
        assert_eq!(b.refs[0].exact, None);
        let id = Id::parse("k3v9q2m8x4c1p", "item").unwrap();
        assert_eq!(b.refs[2].exact, Some((Kind::Item, id)));
    }

    #[test]
    fn references_and_links_pin_from_anywhere() {
        let b = parse(
            "See item/k3v9q2m8x4c1p, (document/p4c1k3v9q2m8x) and \
             https://plm.example/acme/parts/items/m8x4c1pk3v9q2?tab=bom#top.\n\
             Not these: item/nope, https://example.com/items, BRK-1\n\
             A line: item/k3v9q2m8x4c1p/line/8x2m4c1pk3v9q",
        );
        assert_eq!(
            written(&b),
            [
                "item/k3v9q2m8x4c1p",
                "document/p4c1k3v9q2m8x",
                "https://plm.example/acme/parts/items/m8x4c1pk3v9q2?tab=bom#top"
            ]
        );
        assert_eq!(b.refs[1].exact.as_ref().unwrap().0, Kind::Document);
        assert_eq!(
            b.refs[2].exact.as_ref().unwrap().1.as_str(),
            "m8x4c1pk3v9q2"
        );
    }

    #[test]
    fn the_same_part_named_two_ways_is_kept_once() {
        let b = parse("### Items\n\nitem/k3v9q2m8x4c1p\nhttps://h/o/r/items/k3v9q2m8x4c1p\n");
        assert_eq!(written(&b), ["item/k3v9q2m8x4c1p"]);
    }

    #[test]
    fn references_stop_at_the_bound() {
        let lines: String = (0..MAX_REFS + 5).map(|i| format!("N-{i}\n")).collect();
        let b = parse(&format!("### Items\n\n{lines}"));
        assert_eq!(b.refs.len(), MAX_REFS);
        assert!(b.truncated);
    }

    fn cat(seed: &str) -> Catalogue {
        Catalogue::load(&crate::testing::catalogue(seed, 6)).unwrap()
    }

    fn named(s: &str) -> Named {
        parse(&format!("### Items\n\n{s}\n")).refs.remove(0)
    }

    #[test]
    fn a_reference_resolves_by_id_then_number_then_previous_number() {
        let mut own = cat("own");
        let ids: Vec<Id> = own.items.keys().cloned().collect();
        own.items.get_mut(&ids[0]).unwrap().number = "A-1".into();
        own.items.get_mut(&ids[1]).unwrap().number = "A-2".into();
        own.items.get_mut(&ids[1]).unwrap().previous_numbers = vec!["A-1".into(), "OLD-9".into()];
        let ix = Index::new(&[&own], &[]);
        // An ID, bare or as a reference or a link.
        for s in [
            ids[0].to_string(),
            format!("item/{}", ids[0]),
            format!("https://h/o/r/items/{}", ids[0]),
        ] {
            let Names::One(f) = ix.resolve(&named(&s)) else {
                panic!("{s}")
            };
            assert_eq!(
                (f.kind, &f.id, f.number.as_str()),
                (Kind::Item, &ids[0], "A-1")
            );
            assert_eq!(f.catalogue, own.manifest.project.to_string());
        }
        // A live number wins over the same text as a previous number.
        let Names::One(f) = ix.resolve(&named("A-1")) else {
            panic!()
        };
        assert_eq!(f.id, ids[0]);
        // A previous number, when no live one matches.
        let Names::One(f) = ix.resolve(&named("OLD-9")) else {
            panic!()
        };
        assert_eq!(f.id, ids[1]);
        assert_eq!(ix.resolve(&named("NOPE")), Names::Unknown);
        // An ID this catalogue lacks names nothing.
        assert_eq!(ix.resolve(&named("item/zzzzzzzzzzzzz")), Names::Unknown);
    }

    #[test]
    fn the_requests_own_catalogues_come_first_and_ties_are_ambiguous() {
        let (mut own, mut other) = (cat("own"), cat("other"));
        let (a, b) = (
            own.items.keys().next().unwrap().clone(),
            other.items.keys().next().unwrap().clone(),
        );
        let c = other.items.keys().nth(1).unwrap().clone();
        own.items.get_mut(&a).unwrap().number = "X-1".into();
        other.items.get_mut(&b).unwrap().number = "X-1".into();
        other.items.get_mut(&b).unwrap().previous_numbers.clear();
        other.items.get_mut(&c).unwrap().number = "Y-1".into();
        let ix = Index::new(&[&own], &[&other]);
        let Names::One(f) = ix.resolve(&named("X-1")) else {
            panic!()
        };
        assert_eq!(f.id, a, "own first");
        let Names::One(f) = ix.resolve(&named("Y-1")) else {
            panic!()
        };
        assert_eq!(f.catalogue, other.manifest.project.to_string());
        // Two in the same tier and group: ambiguous, in catalogue then ID order.
        let ix = Index::new(&[], &[&own, &other]);
        let Names::Ambiguous(all) = ix.resolve(&named("X-1")) else {
            panic!()
        };
        assert_eq!(all.len(), 2);
        assert!(all[0].catalogue <= all[1].catalogue);
    }

    #[test]
    fn documents_resolve_as_items_do() {
        let files = crate::testing::documents("docs", 4, 3);
        let cat = Catalogue::load(&files).unwrap();
        let (id, d) = cat.documents.iter().next().unwrap();
        let ix = Index::new(&[&cat], &[]);
        for s in [d.number.clone(), format!("document/{id}")] {
            let Names::One(f) = ix.resolve(&named(&s)) else {
                panic!("{s}")
            };
            assert_eq!(
                (f.kind, &f.id, f.name.as_str()),
                (Kind::Document, id, d.title.as_str())
            );
        }
    }

    #[test]
    fn read_answers_ghs_issue_or_a_bare_body() {
        let mut own = cat("own");
        let id = own.items.keys().next().unwrap().clone();
        own.items.get_mut(&id).unwrap().number = "BRK-1".into();
        let issue = json!({
            "number": 12, "title": "Bracket cracks", "url": "https://github.com/acme/parts/issues/12",
            "labels": [{"name": "bug"}, {"name": "change-request"}], "state": "OPEN",
            "body": format!("### Items\n\nBRK-1\nNOPE\nitem/{id}\n\n### Priority\n\nHigh\n\n### Description\n\nIt cracks."),
        });
        let v = read(&issue.to_string(), false, &[&own], &[]).unwrap();
        assert_eq!(v["schema"], 1);
        assert_eq!(
            (&v["number"], &v["title"], &v["closes"]),
            (&json!(12), &json!("Bracket cracks"), &json!("#12"))
        );
        assert_eq!(
            (&v["labelled"], &v["priority"], &v["description"]),
            (&json!(true), &json!("high"), &json!("It cracks."))
        );
        assert!(v.get("reason").is_none());
        // BRK-1 and item/<id> are one part, kept once, as first written.
        let parts = v["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2, "{v}");
        assert_eq!(
            (&parts[0]["as_written"], &parts[0]["id"], &parts[0]["kind"]),
            (&json!("BRK-1"), &json!(id), &json!("item"))
        );
        assert_eq!(parts[1], json!({"as_written": "NOPE", "unknown": true}));
        assert_eq!((&v["notes"], &v["truncated"]), (&json!([]), &json!(false)));

        // A bare body: no number, title or label.
        let b = read("### Items\n\nBRK-1\n", true, &[&own], &[]).unwrap();
        assert!(
            b.get("number").is_none() && b.get("closes").is_none() && b.get("labelled").is_none()
        );
        assert_eq!(b["parts"][0]["number"], "BRK-1");

        // No label among the labels.
        let mut plain = issue.clone();
        plain["labels"] = json!([{"name": "bug"}]);
        assert_eq!(
            read(&plain.to_string(), false, &[&own], &[]).unwrap()["labelled"],
            false
        );
    }

    #[test]
    fn the_seeded_requests_cover_every_shape() {
        let (files, _) = crate::testing::structure("cover", 60);
        let own = Catalogue::load(&files).unwrap();
        let other = Catalogue::load(&crate::testing::documents("cover-docs", 20, 8)).unwrap();
        let seeded = crate::testing::requests("cover", &own, &other, 40);
        assert_eq!(seeded.len(), 40);
        let read: Vec<Value> = seeded
            .iter()
            .map(|(_, b)| read(b, true, &[&own], &[&other]).unwrap())
            .collect();
        let parts = |f: &dyn Fn(&Value) -> bool| {
            read.iter()
                .any(|v| v["parts"].as_array().unwrap().iter().any(f))
        };
        assert!(parts(&|p| p["kind"] == "item"));
        assert!(parts(&|p| p["kind"] == "document"));
        assert!(parts(&|p| p["unknown"] == true));
        assert!(parts(&|p| p["as_written"]
            .as_str()
            .unwrap()
            .starts_with("https://")));
        assert!(parts(&|p| p["as_written"]
            .as_str()
            .unwrap()
            .contains("/line/")));
        assert!(read.iter().any(|v| v["truncated"] == true));
        assert!(
            read.iter()
                .any(|v| v["notes"].as_array().unwrap().len() == 2)
        );
        assert!(read.iter().any(|v| v.get("reason").is_some()));
        assert!(read.iter().any(|v| v.get("priority").is_none()));
        assert!(
            read.iter()
                .any(|v| v["description"].as_str().unwrap().contains("### Steps"))
        );
        assert!(seeded.iter().any(|(_, b)| b.contains("\r\n")));
        // CRLF bodies read as their LF twins do.
        for (_, b) in seeded.iter().filter(|(_, b)| b.contains("\r\n")) {
            let lf = b.replace("\r\n", "\n");
            assert_eq!(
                super::read(b, true, &[&own], &[&other]).unwrap(),
                super::read(&lf, true, &[&own], &[&other]).unwrap()
            );
        }
    }

    #[test]
    fn an_eco_takes_a_requests_title_reason_priority_and_issue() {
        let own = cat("own");
        let gh = json!({"number": 12, "title": "Bracket cracks", "body": "### Reason\n\nDefect\n\n### Priority\n\nHigh\n"});
        let read_answer = read(&gh.to_string(), false, &[&own], &[]).unwrap();
        let service = json!({"schema": 1, "request": {"repo": "acme/parts", "number": 12, "title": "Bracket cracks",
            "reason": "defect", "priority": "high", "closes": "acme/parts#12", "parts": []}});
        for (v, closes) in [
            (gh.clone(), "#12"),
            (read_answer.clone(), "#12"),
            (
                json!({"ok": true, "result": read_answer.clone(), "warnings": []}),
                "#12",
            ),
            (service.clone(), "acme/parts#12"),
        ] {
            let f = for_eco(&v, crate::ecos::New::default(), &[&own]).unwrap();
            assert_eq!(f.fields.title.as_deref(), Some("Bracket cracks"), "{v}");
            assert_eq!(f.fields.reason_category.as_deref(), Some("defect"));
            assert_eq!(f.fields.priority.as_deref(), Some("high"));
            assert_eq!(f.closes, closes);
        }
        // Flags win.
        let mine = crate::ecos::New {
            title: Some("Thicker bracket".into()),
            priority: Some("low".into()),
            ..Default::default()
        };
        let f = for_eco(&gh, mine, &[&own]).unwrap();
        assert_eq!(
            (f.fields.title.as_deref(), f.fields.priority.as_deref()),
            (Some("Thicker bracket"), Some("low"))
        );
        // A long title is cut to an ECO's 200 characters.
        let mut long = gh.clone();
        long["title"] = json!("é".repeat(256));
        assert_eq!(
            for_eco(&long, Default::default(), &[&own])
                .unwrap()
                .fields
                .title
                .unwrap()
                .chars()
                .count(),
            200
        );
        // No issue to close: refused.
        for bad in [
            json!({"body": "words"}),
            json!({"title": "T", "closes": "twelve"}),
            json!([1]),
        ] {
            assert_eq!(
                for_eco(&bad, Default::default(), &[&own]).unwrap_err().code,
                Code::InvalidParam,
                "{bad}"
            );
        }
    }

    #[test]
    fn read_without_a_catalogue_resolves_nothing() {
        let v = read("### Items\n\nBRK-1\nitem/k3v9q2m8x4c1p\n", true, &[], &[]).unwrap();
        assert_eq!(
            v["parts"],
            json!([{"as_written": "BRK-1"},
                   {"as_written": "item/k3v9q2m8x4c1p", "kind": "item", "id": "k3v9q2m8x4c1p"}])
        );
        assert_eq!(read("", true, &[], &[]).unwrap()["parts"], json!([]));
    }

    #[test]
    fn read_lists_what_an_ambiguous_reference_names() {
        let (mut a, mut b) = (cat("own"), cat("other"));
        let (x, y) = (
            a.items.keys().next().unwrap().clone(),
            b.items.keys().next().unwrap().clone(),
        );
        a.items.get_mut(&x).unwrap().number = "X-1".into();
        b.items.get_mut(&y).unwrap().number = "X-1".into();
        let v = read("### Items\n\nX-1\n", true, &[], &[&a, &b]).unwrap();
        assert_eq!(
            v["parts"][0]["ambiguous"].as_array().unwrap().len(),
            2,
            "{v}"
        );
    }

    #[test]
    fn read_refuses_only_what_is_no_issue() {
        for bad in ["not json", "[]", "{\"body\": 3}"] {
            let e = read(bad, false, &[], &[]).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{bad}");
        }
        // No body at all is an empty one.
        assert_eq!(
            read("{\"number\": 3}", false, &[], &[]).unwrap()["description"],
            ""
        );
    }

    #[test]
    fn a_written_body_reads_back() {
        let mut own = cat("own");
        let ids: Vec<Id> = own.items.keys().cloned().collect();
        own.items.get_mut(&ids[0]).unwrap().number = "BRK-1".into();
        // Two items share a number: that one is written by reference.
        own.items.get_mut(&ids[1]).unwrap().number = "DUP".into();
        own.items.get_mut(&ids[2]).unwrap().number = "DUP".into();
        let v = write(
            &own,
            &["BRK-1".into(), ids[1].to_string(), "BRK-1".into()],
            Some("defect"),
            Some("high"),
            Some("It cracks.\n\nTwice."),
        )
        .unwrap();
        assert_eq!(
            (&v["schema"], &v["label"]),
            (&json!(1), &json!("change-request"))
        );
        let body = v["body"].as_str().unwrap();
        assert_eq!(
            body,
            format!(
                "### Items\n\nBRK-1\nitem/{}\n\n### Reason\n\nDefect\n\n### Priority\n\nHigh\n\n### Description\n\nIt cracks.\n\nTwice.\n",
                ids[1]
            )
        );
        let r = read(body, true, &[&own], &[]).unwrap();
        assert_eq!(
            (&r["reason"], &r["priority"], &r["description"]),
            (
                &json!("defect"),
                &json!("high"),
                &json!("It cracks.\n\nTwice.")
            )
        );
        assert_eq!(r["parts"][0]["id"], json!(ids[0]));
        assert_eq!(r["parts"][1]["id"], json!(ids[1]));

        // Nothing chosen is GitHub's empty answer.
        let v = write(&own, &["BRK-1".into()], None, None, None).unwrap();
        assert!(
            v["body"]
                .as_str()
                .unwrap()
                .contains("### Reason\n\n_No response_\n")
        );
    }

    #[test]
    fn write_refuses_what_the_catalogue_or_the_lists_lack() {
        let own = cat("own");
        assert_eq!(
            write(&own, &["NOPE".into()], None, None, None)
                .unwrap_err()
                .code,
            Code::ItemNotFound
        );
        assert_eq!(
            write(&own, &[], None, None, None).unwrap_err().code,
            Code::Usage
        );
        let n = own.items.values().next().unwrap().number.clone();
        let e = write(
            &own,
            std::slice::from_ref(&n),
            None,
            None,
            Some("So:\n### reason\nx"),
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["param"].as_str()),
            (Code::InvalidParam, Some("description"))
        );
        for (r, p) in [(Some("because"), None), (None, Some("urgent"))] {
            assert_eq!(
                write(&own, std::slice::from_ref(&n), r, p, None)
                    .unwrap_err()
                    .code,
                Code::InvalidParam
            );
        }
    }
}
