//! Comments, requests and assumptions (design 1361, ryueda 19.A):
//! `comments/<id>.json`, kind `ryueda.comment`. A person or an agent pins
//! a thread to anything a sheet or board draws, or to an area of one; a
//! request is a comment addressed to the agent, and may carry one write
//! it suggests; an assumption marks a value nobody has confirmed. Never
//! "annotations": in EDA, to annotate is to number designators.
//!
//! Comments count in no revision, so they never trip `--expect`. A pin
//! keeps the reference it was made on and, for a board's part or pad, the
//! occurrence behind it, so a renumbered designator still finds its part;
//! where it was drawn is kept too, so a moved item is told apart from a
//! gone one. Outdated, moved and stale are worked out on reading, never
//! stored.

use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::library::Loaded;
use crate::project::Project;
use crate::session::Session;
use crate::source::{Kind, Source, join};
use crate::write::{Writes, commit, new_id};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The folder comments live in.
pub const COMMENTS: &str = "comments";
pub const KIND: &str = "ryueda.comment";
pub const FORMAT: u64 = 1;

/// What a comment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Type {
    /// A remark pinned to the design, for whoever reads it.
    Comment,
    /// A request to the agent: something to do or answer.
    Request,
    /// A value marked unconfirmed, with what would confirm it.
    Assumption,
}

/// Where a comment stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    /// Someone is working on it (`claimed_by`).
    Claimed,
    Resolved,
    Rejected,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Claimed => "claimed",
            Status::Resolved => "resolved",
            Status::Rejected => "rejected",
        }
    }

    /// Open or claimed: still to be settled.
    pub fn is_open(self) -> bool {
        matches!(self, Status::Open | Status::Claimed)
    }
}

/// Who wrote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct By {
    pub participant: String,
    pub kind: ryu_session::live::Kind,
}

/// An area of a board or a sheet, in its scene's frame (nanometres).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Area {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    #[serde(rename = "box")]
    pub bbox: [[i64; 2]; 2],
}

/// What a comment is pinned to: a reference (`<block>/<object>` on a
/// sheet, `<board>:<owner>` on a board), or an area; an assumption's pin
/// may name a field of what it references.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// For a board's part or pad: its occurrence, so a renumbered
    /// designator still finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
    /// The box it was drawn in when pinned, in its scene's frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<[[i64; 2]; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// An assumption's field: `value`, `mpn`, `rotation`, a parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// A reply in a thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub by: By,
    pub at: u64,
    pub text: String,
}

/// An assumption's verdict once settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// It was right: the evidence says so.
    Confirmed,
    /// It was wrong, and the design was corrected.
    Corrected,
}

/// How a comment was settled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolution {
    pub by: By,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The activity entry of the write that settled it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<u64>,
    /// The commit that settled it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// What shows a confirmed assumption right: a URL, a document, a
    /// measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

/// Status, claim and resolution, one value: two branches never
/// interleave them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<Resolution>,
}

/// What `comment.add`'s `suggest` takes (ryueda 15.C): one write as a
/// request names it. Its params are checked as that method's own when
/// the suggestion is judged; other keys (a pasted JSON-RPC envelope's
/// `jsonrpc` and `id`) are let through unread, as before.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Suggested {
    /// The write's method: `board.rules.set`, `net.add`, …
    pub method: String,
    /// Its params, as the method takes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A write a request suggests: its method and params, checked as a dry
/// run when made (its answer kept as `delta`), and the revisions it was
/// made at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggest {
    pub method: String,
    pub params: Value,
    pub revisions: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<Value>,
}

/// A comment, a request or an assumption.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    #[serde(rename = "type")]
    pub kind: Type,
    pub by: By,
    pub at: u64,
    pub text: String,
    /// An assumption's: what would confirm it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<Pin>,
    /// The view it was made from (a sheet or board, side, layers,
    /// camera), as `view.set` takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest: Option<Suggest>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replies: BTreeMap<String, Reply>,
    pub state: State,
}

pub fn path_of(id: &Id) -> String {
    join(COMMENTS, &format!("{id}.json"))
}

/// UTC seconds now (`RYUEDA_NOW` sets it, for tests).
fn now() -> u64 {
    crate::parts::now()
}

/// What is wrong with a comment in itself: no words, a pin that is
/// neither a reference nor an area (or both), an area on neither a board
/// nor a sheet, an assumption that doesn't say what would confirm it.
pub fn judge(c: &Comment) -> Vec<Fault> {
    let mut out = Vec::new();
    let bad = |pointer: String, why: &str| {
        Fault::error(Code::InvalidDocument, why.to_owned()).with("pointer", pointer)
    };
    if c.text.trim().is_empty() {
        out.push(bad("/text".into(), "a comment says something"));
    }
    if c.kind == Type::Assumption && c.confirm.as_deref().is_none_or(|t| t.trim().is_empty()) {
        out.push(bad(
            "/confirm".into(),
            "an assumption says what would confirm it",
        ));
    }
    for (i, p) in c.pins.iter().enumerate() {
        match (&p.reference, &p.area) {
            (Some(_), None) => {}
            (None, Some(a)) => {
                let on_board = a.board.is_some();
                let on_sheet = a.block.is_some() && a.sheet.is_some();
                if on_board == on_sheet {
                    out.push(bad(
                        format!("/pins/{i}/area"),
                        "an area is on a board (board) or a sheet (block and sheet)",
                    ));
                }
            }
            _ => out.push(bad(
                format!("/pins/{i}"),
                "a pin is a reference (ref) or an area, one of them",
            )),
        }
    }
    if c.state.status == Status::Claimed && c.state.claimed_by.is_none() {
        out.push(bad(
            "/state/claimed_by".into(),
            "a claimed comment names who claimed it",
        ));
    }
    out
}

/// Every comment in `comments/`, and the faults of files there that
/// aren't comments.
#[allow(clippy::type_complexity)]
pub fn load(src: &dyn Source) -> Result<(BTreeMap<Id, Loaded<Comment>>, Vec<Fault>)> {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    for (file, kind) in src.list(COMMENTS)? {
        let path = join(COMMENTS, &file);
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, "comment").ok());
        let (Kind::File, Some(id)) = (kind, id) else {
            faults.push(
                Fault::warning(
                    Code::UnknownFile,
                    format!("{path} isn't a comment (comments/<id>.json)"),
                )
                .with("path", &path),
            );
            continue;
        };
        let Some(bytes) = src.read(&path)? else {
            continue;
        };
        let loaded = match crate::doc::read::<Comment>(&bytes, &path, KIND, FORMAT) {
            Ok(c) => Loaded {
                faults: judge(&c)
                    .into_iter()
                    .map(|f| f.with("path", &path))
                    .collect(),
                item: Ok(c),
            },
            Err(e) => Loaded {
                item: Err(e.with("path", &path)),
                faults: Vec::new(),
            },
        };
        out.insert(id, loaded);
    }
    Ok((out, faults))
}

/// A board reference's board, by ID, and the reference with the board's
/// ID; `None` for a sheet's reference.
pub fn board_of(p: &Project, reference: &str) -> Result<Option<(Id, String)>> {
    let Some((prefix, rest)) = reference.split_once(':') else {
        return Ok(None);
    };
    match crate::board::cmd::find(p, prefix) {
        Ok(b) => Ok(Some((b.id.clone(), format!("{}:{rest}", b.id)))),
        Err(e) if e.code == Code::BoardNotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Each board's scene owners, asked once: `None` for a board that doesn't
/// build.
#[derive(Default)]
pub struct Owners(BTreeMap<Id, Option<Vec<crate::board::scene::Owner>>>);

impl Owners {
    /// The owners of every board `comments` pin, from the session's kept
    /// flattening.
    pub fn of_session<'a>(
        session: &mut Session,
        comments: impl IntoIterator<Item = &'a Comment>,
    ) -> Owners {
        let boards = boards_pinned(session.project(), comments);
        let mut out = Owners::default();
        for b in boards {
            let owners = session.board_scene_owners(&b).ok();
            out.0.insert(b, owners);
        }
        out
    }

    /// Board `id`'s owners from its shapes, as `board render` has them.
    pub fn of_shapes(id: &Id, shapes: &crate::board::shapes::BoardShapes) -> Owners {
        let owners = crate::board::scene::owners(shapes, &mut Default::default());
        Owners(BTreeMap::from([(id.clone(), Some(owners))]))
    }

    /// The owners of every board `comments` pin, built from `p` (a
    /// revision's project, or `check`'s).
    pub fn of_project<'a>(p: &Project, comments: impl IntoIterator<Item = &'a Comment>) -> Owners {
        let mut out = Owners::default();
        for b in boards_pinned(p, comments) {
            let owners = p.boards.get(&b).and_then(|files| {
                crate::board::shapes::build(p, files)
                    .ok()
                    .map(|s| crate::board::scene::owners(&s, &mut Default::default()))
            });
            out.0.insert(b, owners);
        }
        out
    }
}

/// The boards `comments`' pins name, each once.
fn boards_pinned<'a>(
    p: &Project,
    comments: impl IntoIterator<Item = &'a Comment>,
) -> std::collections::BTreeSet<Id> {
    let mut out = std::collections::BTreeSet::new();
    for c in comments {
        for pin in &c.pins {
            if let Some(r) = &pin.reference
                && let Ok(Some((b, _))) = board_of(p, r)
            {
                out.insert(b);
            }
            if let Some(b) = pin.area.as_ref().and_then(|a| a.board.as_deref())
                && let Ok(f) = crate::board::cmd::find(p, b)
            {
                out.insert(f.id.clone());
            }
        }
    }
    out
}

fn boxed(b: [i64; 4]) -> [[i64; 2]; 2] {
    [[b[0], b[1]], [b[2], b[3]]]
}

/// Where a board reference stands, by its occurrence when its designator
/// no longer names anything: the reference found and its box and side.
fn on_board(
    p: &Project,
    owners: &Owners,
    board: &Id,
    reference: &str,
    occurrence: Option<&str>,
) -> Option<(String, crate::board::scene::Located)> {
    let list = owners.0.get(board)?.as_ref()?;
    if let Some(at) = crate::board::scene::locate(list, reference) {
        return Some((reference.to_owned(), at));
    }
    // Its part renumbered: the occurrence's designator now, with the pad
    // after it.
    let occ = occurrence?;
    let rest = reference.split_once(':')?.1;
    let pad = rest.split_once('/').map(|(_, pad)| pad);
    let names = crate::board::clash::occurrence_names(&[p], board);
    let label = names
        .iter()
        .find(|(label, o)| *o == occ && *label != occ)
        .map(|(label, _)| label.clone())?;
    let now = match pad {
        Some(pad) => format!("{board}:{label}/{pad}"),
        None => format!("{board}:{label}"),
    };
    crate::board::scene::locate(list, &now).map(|at| (now, at))
}

/// A board part's or pad's occurrence: what a renumber doesn't move.
fn occurrence_of(p: &Project, board: &Id, reference: &str) -> Option<String> {
    let rest = reference.split_once(':')?.1;
    if rest.contains('/')
        && ["track/", "via/", "hole/", "pour/", "drawing/", "keepout/"]
            .iter()
            .any(|k| rest.starts_with(k))
    {
        return None;
    }
    let part = rest.split('/').next()?;
    let names = crate::board::clash::occurrence_names(&[p], board);
    names.get(part).filter(|o| o.as_str() != part).cloned()
}

/// A library object's reference (ryueda 19.E): `lib/<alias>/<kind>/<id>`,
/// as `libcomp list` and `symbol list` name them, split into its alias,
/// kind and ID; `None` for anything else.
pub fn library_object(r: &str) -> Option<(String, crate::library::ObjKind, String)> {
    match r.split('/').collect::<Vec<_>>().as_slice() {
        ["lib", alias, kind, id] if !alias.is_empty() && !id.is_empty() => Some((
            (*alias).to_owned(),
            crate::library::ObjKind::parse(kind)?,
            (*id).to_owned(),
        )),
        _ => None,
    }
}

/// Where a pin is drawn now: `{ref, stands: true, kind, board, side, box}`
/// on a board, `{ref, stands: true, kind, block, sheet, box}` on a sheet
/// (`sheet` and `box` null for what no sheet draws), an area as it was
/// pinned (`{area: true, …}`), else `{ref, stands: false, why}`; `moved`
/// when its box isn't where it was pinned, `renamed` with the reference
/// it was pinned on when its designator moved, `field` an assumption's.
pub fn place(p: &Project, owners: &Owners, pin: &Pin) -> Value {
    let mut v = place_of(p, owners, pin);
    if let Some(f) = &pin.field {
        v["field"] = json!(f);
    }
    v
}

fn place_of(p: &Project, owners: &Owners, pin: &Pin) -> Value {
    if let Some(a) = &pin.area {
        let mut v = json!({"area": true, "stands": true, "box": a.bbox});
        match &a.board {
            Some(b) => match crate::board::cmd::find(p, b) {
                Ok(f) => v["board"] = json!(f.id),
                Err(_) => {
                    return json!({"area": true, "stands": false, "why": "board_gone",
                                        "board": b, "box": a.bbox});
                }
            },
            None => {
                v["block"] = json!(a.block);
                v["sheet"] = json!(a.sheet);
            }
        }
        return v;
    }
    let Some(r) = &pin.reference else {
        return json!({"stands": false, "why": "no_pin"});
    };
    let gone = |why: &str| json!({"ref": r, "stands": false, "why": why});
    // A library's symbol, footprint or component (ryueda 19.E): it stands
    // while its library holds it, and no sheet or board draws it.
    if let Some((alias, kind, id)) = library_object(r) {
        return match p.library(&alias) {
            Ok(l) if l.has(kind, &id) => json!({
                "ref": r, "stands": true, "kind": kind.as_str(), "library": alias,
                "block": null, "sheet": null, "box": null,
            }),
            Ok(_) => gone("gone"),
            Err(_) => gone("library_gone"),
        };
    }
    match board_of(p, r) {
        Ok(Some((board, reference))) => {
            match on_board(p, owners, &board, &reference, pin.occurrence.as_deref()) {
                Some((now, at)) => {
                    let mut v = json!({
                        "ref": now, "stands": true,
                        "kind": crate::board::scene::kind_of(&now),
                        "board": board, "side": at.side, "box": boxed(at.bbox),
                    });
                    if now != reference {
                        v["renamed"] = json!(r);
                    }
                    if pin.was.is_some_and(|w| w != boxed(at.bbox)) {
                        v["moved"] = json!(true);
                    }
                    v
                }
                None if owners.0.get(&board).is_some_and(Option::is_none) => gone("board_unbuilt"),
                None => gone("gone"),
            }
        }
        Ok(None) => {
            // A board named but gone reads as a sheet's reference that
            // doesn't resolve.
            let resolved = match crate::refs::resolve(p, r) {
                Ok(x) => x,
                Err(_) => {
                    return gone(if r.contains(':') && !r.contains('/') {
                        "board_gone"
                    } else {
                        "gone"
                    });
                }
            };
            let kind = json!(resolved.kind);
            match crate::scene::locate(p, &resolved, r, &crate::view::View::default()) {
                Ok(f) => {
                    let b = [
                        [f.boxed.min[0], f.boxed.min[1]],
                        [f.boxed.max[0], f.boxed.max[1]],
                    ];
                    let mut v = json!({"ref": r, "stands": true, "kind": kind,
                                       "block": resolved.block, "sheet": f.shown.sheet,
                                       "box": b});
                    if pin.was.is_some_and(|w| w != b) {
                        v["moved"] = json!(true);
                    }
                    v
                }
                Err(_) => json!({"ref": r, "stands": true, "kind": kind,
                                 "block": resolved.block, "sheet": null, "box": null}),
            }
        }
        Err(e) => json!({"ref": r, "stands": false, "why": "error", "error": e}),
    }
}

/// A pin as made from what was asked: a reference resolved now (refused
/// as `ryueda resolve` refuses it, or `board_reference_not_found`), with
/// its occurrence and where it is drawn; or an area.
pub fn pin_now(p: &Project, owners: &Owners, asked: &Asked) -> Result<Pin> {
    if let Some(a) = &asked.area {
        let mut a = a.clone();
        if let Some(b) = &a.board {
            a.board = Some(crate::board::cmd::find(p, b)?.id.to_string());
        }
        let pin = Pin {
            reference: None,
            occurrence: None,
            was: None,
            area: Some(a),
            field: asked.field.clone(),
        };
        let probe = Comment {
            pins: vec![pin.clone()],
            ..blank()
        };
        if let Some(f) = judge(&probe).into_iter().next() {
            return Err(f.error.with("param", "area"));
        }
        return Ok(pin);
    }
    let Some(r) = asked.reference.as_deref() else {
        return Err(Error::new(
            Code::InvalidParam,
            "a pin is a reference (--ref) or an area (--area)",
        )
        .with("param", "ref"));
    };
    if let Some((alias, kind, id)) = library_object(r) {
        let l = p.library(&alias)?;
        if !l.has(kind, &id) {
            return Err(Error::new(
                Code::RefUnresolved,
                format!("{r}: library {alias} has no {} {id}", kind.as_str()),
            )
            .with("ref", r)
            .with("closest", json!([])));
        }
        return Ok(Pin {
            reference: Some(r.to_owned()),
            occurrence: None,
            was: None,
            area: None,
            field: asked.field.clone(),
        });
    }
    let (reference, occurrence, board) = match board_of(p, r)? {
        Some((board, reference)) => {
            let occurrence = occurrence_of(p, &board, &reference);
            (reference, occurrence, Some(board))
        }
        None => {
            crate::refs::resolve(p, r)?;
            (r.to_owned(), None, None)
        }
    };
    let mut pin = Pin {
        reference: Some(reference.clone()),
        occurrence,
        was: None,
        area: None,
        field: asked.field.clone(),
    };
    let at = place(p, owners, &pin);
    if at["stands"] != true {
        let board = board.map(|b| b.to_string()).unwrap_or_default();
        return Err(Error::new(
            Code::BoardReferenceNotFound,
            format!(
                "nothing on the board answers to {reference}; `ryueda board scene` lists its owners"
            ),
        )
        .with("board", board)
        .with("reference", reference));
    }
    // Where a board item is drawn is kept, so a moved one is told apart
    // from a gone one; a sheet's boxes move with every relayout (a value
    // written longer), so a sheet's pin keeps none.
    if pin
        .reference
        .as_deref()
        .is_some_and(|r| r.contains(':') && board_of(p, r).ok().flatten().is_some())
    {
        pin.was = serde_json::from_value(at["box"].clone()).ok();
    }
    Ok(pin)
}

/// A pin as a request asks for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

fn blank() -> Comment {
    Comment {
        kind: Type::Comment,
        by: By {
            participant: String::new(),
            kind: ryu_session::live::Kind::Agent,
        },
        at: 0,
        text: "x".into(),
        confirm: None,
        pins: Vec::new(),
        view: None,
        suggest: None,
        replies: BTreeMap::new(),
        state: State {
            status: Status::Open,
            claimed_by: None,
            resolution: None,
        },
    }
}

fn not_found(id: &str) -> Error {
    Error::new(
        Code::CommentNotFound,
        format!("no comment {id}: `ryueda comments` lists them"),
    )
    .with("comment", id)
}

fn find<'a>(p: &'a Project, id: &str) -> Result<(Id, &'a Comment)> {
    let (k, l) = p
        .comments
        .iter()
        .find(|(k, _)| k.as_str() == id)
        .ok_or_else(|| not_found(id))?;
    Ok((k.clone(), l.item.as_ref().map_err(Clone::clone)?))
}

fn not_open(id: &Id, c: &Comment, why: &str) -> Error {
    let mut e = Error::new(
        Code::CommentNotOpen,
        format!("comment {id} is {}: {why}", c.state.status.word()),
    )
    .with("comment", id.as_str())
    .with("status", c.state.status.word());
    if let Some(who) = &c.state.claimed_by {
        e = e.with("claimed_by", who);
    }
    e
}

fn write(session: &mut Session, id: &Id, c: &Comment, what: &str) -> Result<Value> {
    let mut w = Writes::default();
    w.put(path_of(id), c, KIND);
    commit(session, &format!("comment {id} {what}"), w)?;
    Ok(json!({"comment": id, "path": path_of(id), "status": c.state.status}))
}

/// What `comment.add` and `assume` make.
pub struct New<'a> {
    pub kind: Type,
    pub text: &'a str,
    pub confirm: Option<&'a str>,
    pub pins: &'a [Asked],
    pub view: Option<Value>,
    pub suggest: Option<Suggest>,
    pub id: Option<&'a str>,
}

/// `comment.add`: a comment, request or assumption, open, by `by`, its
/// pins resolved now.
pub fn add(session: &mut Session, by: By, n: New) -> Result<Value> {
    let text = n.text.trim();
    if text.is_empty() {
        return Err(
            Error::new(Code::InvalidParam, "a comment says something: give --text")
                .with("param", "text"),
        );
    }
    let confirm = n.confirm.map(str::trim).filter(|t| !t.is_empty());
    if n.kind == Type::Assumption && confirm.is_none() {
        return Err(Error::new(
            Code::InvalidParam,
            "an assumption says what would confirm it: give --confirm",
        )
        .with("param", "confirm"));
    }
    if n.kind != Type::Assumption && confirm.is_some() {
        return Err(Error::new(
            Code::InvalidParam,
            "--confirm is an assumption's: use `ryueda assume`",
        )
        .with("param", "confirm"));
    }
    if n.suggest.is_some() && n.kind != Type::Request {
        return Err(Error::new(
            Code::InvalidParam,
            "a suggested write is a request's: add --request",
        )
        .with("param", "suggest"));
    }
    let owners = Owners::of_session(
        session,
        &[Comment {
            pins: n
                .pins
                .iter()
                .map(|a| Pin {
                    reference: a.reference.clone(),
                    occurrence: None,
                    was: None,
                    area: a.area.clone(),
                    field: None,
                })
                .collect(),
            ..blank()
        }],
    );
    let p = session.project();
    let pins = n
        .pins
        .iter()
        .map(|a| pin_now(p, &owners, a))
        .collect::<Result<Vec<_>>>()?;
    let id = new_id(n.id, "comment", |s| {
        p.comments.keys().any(|k| k.as_str() == s)
    })?;
    let c = Comment {
        kind: n.kind,
        by,
        at: now(),
        text: text.to_owned(),
        confirm: confirm.map(str::to_owned),
        pins,
        view: n.view,
        suggest: n.suggest,
        replies: BTreeMap::new(),
        state: State {
            status: Status::Open,
            claimed_by: None,
            resolution: None,
        },
    };
    let what = match c.kind {
        Type::Comment => "added",
        Type::Request => "requested",
        Type::Assumption => "assumed",
    };
    write(session, &id, &c, what)
}

/// `comment.reply`: a reply in a comment's thread, open or not.
pub fn reply(session: &mut Session, by: By, id: &str, text: &str) -> Result<Value> {
    let text = text.trim();
    if text.is_empty() {
        return Err(
            Error::new(Code::InvalidParam, "a reply says something: give --text")
                .with("param", "text"),
        );
    }
    let p = session.project();
    let (cid, before) = find(p, id)?;
    let rid = new_id(None, "reply", |s| before.replies.contains_key(s))?;
    let mut c = before.clone();
    c.replies.insert(
        rid.to_string(),
        Reply {
            by,
            at: now(),
            text: text.to_owned(),
        },
    );
    let mut v = write(session, &cid, &c, &format!("reply {rid}"))?;
    v["reply"] = json!(rid);
    Ok(v)
}

/// `comment.claim`: an open comment taken on by `by`; claiming one's own
/// claim again is no change. Someone else's claim is `comment_not_open`.
pub fn claim(session: &mut Session, by: By, id: &str) -> Result<Value> {
    let p = session.project();
    let (cid, before) = find(p, id)?;
    match before.state.status {
        Status::Open => {}
        Status::Claimed if before.state.claimed_by.as_deref() == Some(&by.participant) => {
            return Ok(json!({"comment": cid, "path": path_of(&cid), "status": "claimed"}));
        }
        _ => {
            return Err(not_open(
                &cid,
                before,
                "only an open comment can be claimed",
            ));
        }
    }
    let mut c = before.clone();
    c.state = State {
        status: Status::Claimed,
        claimed_by: Some(by.participant),
        resolution: None,
    };
    write(session, &cid, &c, "claimed")
}

/// How `comment.resolve` settles a comment.
#[derive(Default)]
pub struct Settle<'a> {
    pub note: Option<&'a str>,
    pub activity: Option<u64>,
    pub commit: Option<&'a str>,
    pub verdict: Option<Verdict>,
    pub evidence: Option<&'a str>,
}

/// `comment.resolve` and `comment.reject`: an open (or claimed: by the
/// one resolving, or anyone rejecting) comment settled, saying how. An
/// assumption resolves with a verdict, `confirmed` with evidence.
pub fn close(session: &mut Session, by: By, id: &str, status: Status, s: Settle) -> Result<Value> {
    let p = session.project();
    let (cid, before) = find(p, id)?;
    if !before.state.status.is_open() {
        return Err(not_open(
            &cid,
            before,
            "it is already settled; reopen it first",
        ));
    }
    if let Some(who) = &before.state.claimed_by
        && *who != by.participant
        && status == Status::Resolved
    {
        return Err(not_open(&cid, before, "someone else has claimed it"));
    }
    let note = s.note.map(str::trim).filter(|t| !t.is_empty());
    if status == Status::Rejected && note.is_none() {
        return Err(
            Error::new(Code::InvalidParam, "a rejection says why: give --note")
                .with("param", "note"),
        );
    }
    let evidence = s.evidence.map(str::trim).filter(|t| !t.is_empty());
    if before.kind == Type::Assumption && status == Status::Resolved {
        match s.verdict {
            None => {
                return Err(Error::new(
                    Code::InvalidParam,
                    "an assumption resolves with a verdict: --verdict confirmed (with --evidence) or corrected",
                )
                .with("param", "verdict"));
            }
            Some(Verdict::Confirmed) if evidence.is_none() => {
                return Err(Error::new(
                    Code::InvalidParam,
                    "a confirmed assumption says what confirms it: give --evidence",
                )
                .with("param", "evidence"));
            }
            _ => {}
        }
    } else if s.verdict.is_some() {
        return Err(Error::new(
            Code::InvalidParam,
            "a verdict is an assumption's, when it is resolved",
        )
        .with("param", "verdict"));
    }
    let mut c = before.clone();
    c.state = State {
        status,
        claimed_by: None,
        resolution: Some(Resolution {
            by,
            at: now(),
            note: note.map(str::to_owned),
            activity: s.activity,
            commit: s.commit.map(str::to_owned),
            verdict: s.verdict,
            evidence: evidence.map(str::to_owned),
        }),
    };
    write(session, &cid, &c, status.word())
}

/// `comment.reopen`: a settled (or claimed) comment open again.
pub fn reopen(session: &mut Session, id: &str) -> Result<Value> {
    let p = session.project();
    let (cid, before) = find(p, id)?;
    if before.state.status == Status::Open {
        return Err(not_open(&cid, before, "it is open already"));
    }
    let mut c = before.clone();
    c.state = State {
        status: Status::Open,
        claimed_by: None,
        resolution: None,
    };
    write(session, &cid, &c, "reopened")
}

/// Refuses a change to comment `id` by anyone but its author, or once it
/// is no longer open and unclaimed.
fn authors_own(cid: &Id, c: &Comment, by: &By) -> Result<()> {
    if c.by.participant != by.participant {
        return Err(Error::new(
            Code::CommentNotOpen,
            format!("comment {cid} is {}'s to change", c.by.participant),
        )
        .with("comment", cid.as_str())
        .with("status", c.state.status.word())
        .with("author", &c.by.participant));
    }
    if c.state.status != Status::Open {
        return Err(not_open(
            cid,
            c,
            "only an open, unclaimed comment can be changed",
        ));
    }
    Ok(())
}

/// `comment.edit`: its author's open, unclaimed comment's words, what
/// confirms it, or its pins, changed.
pub fn edit(
    session: &mut Session,
    by: By,
    id: &str,
    text: Option<&str>,
    confirm: Option<&str>,
    pins: Option<&[Asked]>,
) -> Result<Value> {
    let (cid, before) = {
        let p = session.project();
        let (cid, c) = find(p, id)?;
        (cid, c.clone())
    };
    authors_own(&cid, &before, &by)?;
    let mut c = before.clone();
    if let Some(t) = text {
        c.text = t.trim().to_owned();
    }
    if let Some(t) = confirm {
        if c.kind != Type::Assumption {
            return Err(
                Error::new(Code::InvalidParam, "--confirm is an assumption's")
                    .with("param", "confirm"),
            );
        }
        c.confirm = Some(t.trim().to_owned());
    }
    if let Some(asked) = pins {
        let probe: Vec<Comment> = vec![Comment {
            pins: asked
                .iter()
                .map(|a| Pin {
                    reference: a.reference.clone(),
                    occurrence: None,
                    was: None,
                    area: a.area.clone(),
                    field: None,
                })
                .collect(),
            ..blank()
        }];
        let owners = Owners::of_session(session, &probe);
        let p = session.project();
        c.pins = asked
            .iter()
            .map(|a| pin_now(p, &owners, a))
            .collect::<Result<Vec<_>>>()?;
    }
    if let Some(f) = judge(&c).into_iter().next() {
        return Err(f.error.with("param", "text"));
    }
    write(session, &cid, &c, "edited")
}

/// `comment.delete`: its author's open, unclaimed comment gone.
pub fn delete(session: &mut Session, by: By, id: &str) -> Result<Value> {
    let (cid, before) = {
        let p = session.project();
        let (cid, c) = find(p, id)?;
        (cid, c.clone())
    };
    authors_own(&cid, &before, &by)?;
    let mut w = Writes::default();
    w.delete(path_of(&cid));
    commit(session, &format!("comment {cid} deleted"), w)?;
    Ok(json!({"comment": cid, "path": path_of(&cid), "deleted": true}))
}

/// Which open comments come first, then the rest; oldest first within
/// each, by ID after: the order numbers are given in.
fn ordered(p: &Project) -> Vec<(&Id, &Comment)> {
    let mut list: Vec<(&Id, &Comment)> = p
        .comments
        .iter()
        .filter_map(|(id, l)| l.item.as_ref().ok().map(|c| (id, c)))
        .collect();
    list.sort_by(|a, b| {
        (!a.1.state.status.is_open(), a.1.at, a.0).cmp(&(!b.1.state.status.is_open(), b.1.at, b.0))
    });
    list
}

/// Each open comment's number, from 1, oldest first: the numbers
/// `render --comments` draws and the window shows.
pub fn numbers(p: &Project) -> BTreeMap<Id, u64> {
    ordered(p)
        .into_iter()
        .filter(|(_, c)| c.state.status.is_open())
        .enumerate()
        .map(|(i, (id, _))| (id.clone(), i as u64 + 1))
        .collect()
}

/// A comment as listings give it: its fields, its number while open,
/// each pin where it is drawn now, and `outdated` (the pins that no
/// longer stand), `moved` and `stale` (a suggestion whose revisions
/// moved) as they are now.
pub fn view(
    p: &Project,
    owners: &Owners,
    numbers: &BTreeMap<Id, u64>,
    id: &Id,
    c: &Comment,
) -> Value {
    let mut v = serde_json::to_value(c).expect("comments serialize");
    v["comment"] = json!(id);
    v["path"] = json!(path_of(id));
    if let Some(n) = numbers.get(id) {
        v["number"] = json!(n);
    }
    let at: Vec<Value> = c.pins.iter().map(|pin| place(p, owners, pin)).collect();
    let outdated: Vec<&Value> = at.iter().filter(|a| a["stands"] != true).collect();
    if !outdated.is_empty() {
        v["outdated"] = json!(outdated);
    }
    if at.iter().any(|a| a["moved"] == true) {
        v["moved"] = json!(true);
    }
    if let Some(s) = &c.suggest {
        let moved = moved_revisions(p, &s.revisions);
        if !moved.is_empty() {
            v["stale"] = json!(moved);
        }
    }
    v["at_now"] = json!(at);
    v
}

/// The revisions in `revisions` (`project`, `board:<id>`) that moved:
/// `{scope: {was, now}}`.
pub fn moved_revisions(
    p: &Project,
    revisions: &BTreeMap<String, String>,
) -> BTreeMap<String, Value> {
    revisions
        .iter()
        .filter_map(|(scope, was)| {
            let now = match scope.strip_prefix("board:") {
                None if scope == "project" => Some(p.revision.clone()),
                None => None,
                Some(b) => Id::parse(b, "board")
                    .ok()
                    .and_then(|id| p.boards.get(&id))
                    .map(|b| b.revision.clone()),
            };
            (now.as_deref() != Some(was.as_str()))
                .then(|| (scope.clone(), json!({"was": was, "now": now})))
        })
        .collect()
}

/// What `comment.list` filters by.
#[derive(Default)]
pub struct Filter<'a> {
    pub open: bool,
    pub kind: Option<Type>,
    pub by: Option<&'a str>,
    pub reference: Option<&'a str>,
}

/// `comment.list`: the comments, open first then the rest, oldest first,
/// as [`view`] gives each; with `open`, open and claimed ones only.
pub fn list(session: &mut Session, f: &Filter) -> Result<Value> {
    let items: Vec<Comment> = session
        .project()
        .comments
        .values()
        .filter_map(|l| l.item.as_ref().ok().cloned())
        .collect();
    let owners = Owners::of_session(session, &items);
    let p = session.project();
    Ok(list_with(p, &owners, f))
}

pub fn list_with(p: &Project, owners: &Owners, f: &Filter) -> Value {
    let numbers = numbers(p);
    let comments: Vec<Value> = ordered(p)
        .into_iter()
        .filter(|(_, c)| !f.open || c.state.status.is_open())
        .filter(|(_, c)| f.kind.is_none_or(|k| k == c.kind))
        .filter(|(_, c)| f.by.is_none_or(|b| c.by.participant == b))
        .filter(|(_, c)| {
            f.reference.is_none_or(|r| {
                c.pins.iter().any(|pin| {
                    pin.reference
                        .as_deref()
                        .is_some_and(|x| x == r || x.ends_with(&format!(":{r}")))
                })
            })
        })
        .map(|(id, c)| view(p, owners, &numbers, id, c))
        .collect();
    let broken: Vec<Value> = p
        .comments
        .iter()
        .filter_map(|(id, l)| {
            l.item
                .as_ref()
                .err()
                .map(|e| json!({"comment": id, "path": path_of(id), "error": e}))
        })
        .collect();
    let open = p
        .comments
        .values()
        .filter(|l| l.item.as_ref().is_ok_and(|c| c.state.status.is_open()))
        .count();
    let mut v = json!({"comments": comments, "open": open});
    if !broken.is_empty() {
        v["unreadable"] = json!(broken);
    }
    v
}

/// `comment.show`: one comment as [`view`] gives it.
pub fn show(session: &mut Session, id: &str) -> Result<Value> {
    let (cid, c) = {
        let (cid, c) = find(session.project(), id)?;
        (cid, c.clone())
    };
    let owners = Owners::of_session(session, std::slice::from_ref(&c));
    let p = session.project();
    Ok(view(p, &owners, &numbers(p), &cid, &c))
}

/// Each comment's hash, by ID: what `comment.changed` compares. An
/// unreadable file hashes its error.
pub fn hashes(p: &Project) -> BTreeMap<String, String> {
    p.comments
        .iter()
        .map(|(id, l)| {
            let v = match &l.item {
                Ok(c) => json!(c),
                Err(e) => json!({"error": e}),
            };
            let h = blake3::hash(v.to_string().as_bytes());
            (id.to_string(), h.to_hex()[..16].to_owned())
        })
        .collect()
}

/// `comment.changed`'s params for each comment that moved between
/// `before` and `p`: `{comment, change: added | changed | removed, type,
/// status, by}` (the author), with the participant who last replied or
/// settled it as `last`.
pub fn changes(before: &BTreeMap<String, String>, p: &Project) -> Vec<Value> {
    let now = hashes(p);
    let mut out = Vec::new();
    for (id, h) in &now {
        let change = match before.get(id) {
            None => "added",
            Some(b) if b != h => "changed",
            Some(_) => continue,
        };
        let c = p
            .comments
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .and_then(|(_, l)| l.item.as_ref().ok());
        let mut v = json!({"comment": id, "change": change});
        if let Some(c) = c {
            v["type"] = json!(c.kind);
            v["status"] = json!(c.state.status);
            v["by"] = json!(c.by.participant);
            let last_reply = c.replies.values().max_by_key(|r| r.at);
            let settled = c.state.resolution.as_ref();
            let last = match (last_reply, settled) {
                (Some(r), Some(s)) if s.at >= r.at => Some(&s.by),
                (Some(r), _) => Some(&r.by),
                (None, Some(s)) => Some(&s.by),
                (None, None) => None,
            };
            if let Some(l) = last {
                v["last"] = json!(l.participant);
            }
        }
        out.push(v);
    }
    for id in before.keys().filter(|k| !now.contains_key(*k)) {
        out.push(json!({"comment": id, "change": "removed"}));
    }
    out
}

/// What `check` lists of comments: each open assumption
/// (`assumption_open`), and each open comment with a pin that no longer
/// stands (`comment_outdated`), both warnings.
pub fn check_faults(p: &Project) -> Vec<Fault> {
    let items: Vec<&Comment> = p
        .comments
        .values()
        .filter_map(|l| l.item.as_ref().ok())
        .filter(|c| c.state.status.is_open())
        .collect();
    if items.is_empty() {
        return Vec::new();
    }
    let owners = Owners::of_project(p, items.iter().copied());
    let mut out = Vec::new();
    for (id, c) in ordered(p) {
        if !c.state.status.is_open() {
            continue;
        }
        let at: Vec<Value> = c.pins.iter().map(|pin| place(p, &owners, pin)).collect();
        if c.kind == Type::Assumption {
            out.push(
                Fault::warning(Code::AssumptionOpen, format!("assumption {id}: {}", c.text))
                    .with("comment", id.as_str())
                    .with("pins", json!(at))
                    .with("confirm", c.confirm.clone().unwrap_or_default()),
            );
        }
        let outdated: Vec<&Value> = at.iter().filter(|a| a["stands"] != true).collect();
        if !outdated.is_empty() {
            out.push(
                Fault::warning(
                    Code::CommentOutdated,
                    format!(
                        "comment {id} is pinned to what no longer exists: {}",
                        outdated
                            .iter()
                            .filter_map(|a| a["ref"].as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
                .with("comment", id.as_str())
                .with("pins", json!(outdated)),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(json: &str) -> Comment {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_comment_reads_and_judges_its_pins() {
        let c = comment(
            r#"{"type": "comment", "by": {"participant": "ann", "kind": "human"}, "at": 1,
                "text": "too close", "pins": [{"ref": "main:via/v1"}],
                "state": {"status": "open"}}"#,
        );
        assert!(judge(&c).is_empty());
        let mut bad = c.clone();
        bad.pins.push(Pin {
            reference: Some("b/r1".into()),
            occurrence: None,
            was: None,
            area: Some(Area {
                board: Some("main".into()),
                block: None,
                sheet: None,
                bbox: [[0, 0], [1, 1]],
            }),
            field: None,
        });
        let f = judge(&bad);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].error.details["pointer"], "/pins/1");
        // An area on both a board and a sheet, or neither, is refused.
        bad.pins[1].reference = None;
        bad.pins[1].area.as_mut().unwrap().block = Some("b".into());
        bad.pins[1].area.as_mut().unwrap().sheet = Some("s1".into());
        assert_eq!(judge(&bad)[0].error.details["pointer"], "/pins/1/area");
        // An assumption says what would confirm it.
        let mut a = c.clone();
        a.kind = Type::Assumption;
        assert_eq!(judge(&a)[0].error.details["pointer"], "/confirm");
        a.confirm = Some("the datasheet".into());
        assert!(judge(&a).is_empty());
        // An unknown field doesn't read.
        assert!(
            serde_json::from_str::<Comment>(
                r#"{"type": "comment", "by": {"participant": "a", "kind": "agent"}, "at": 1,
                    "text": "t", "state": {"status": "open"}, "colour": "red"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn open_comments_are_numbered_oldest_first() {
        let (_d, mut p) = crate::netlist::tests::project(&[]);
        let mk = |at: u64, status: Status| Loaded {
            item: Ok(Comment {
                at,
                state: State {
                    status,
                    claimed_by: (status == Status::Claimed).then(|| "agent".to_owned()),
                    resolution: None,
                },
                ..blank()
            }),
            faults: Vec::new(),
        };
        let id = |s: &str| Id::parse(s, "comment").unwrap();
        p.comments.insert(id("c3"), mk(3, Status::Open));
        p.comments.insert(id("c1"), mk(5, Status::Resolved));
        p.comments.insert(id("c2"), mk(1, Status::Claimed));
        let n = numbers(&p);
        assert_eq!(n.get(&id("c2")), Some(&1));
        assert_eq!(n.get(&id("c3")), Some(&2));
        assert_eq!(n.get(&id("c1")), None);
        let order: Vec<&str> = ordered(&p).iter().map(|(i, _)| i.as_str()).collect();
        assert_eq!(order, ["c2", "c3", "c1"]);
    }

    #[test]
    fn a_suggestions_moved_revisions_are_named() {
        let (_d, p) = crate::netlist::tests::project(&[]);
        let revs = BTreeMap::from([("project".to_owned(), "old".to_owned())]);
        let moved = moved_revisions(&p, &revs);
        assert_eq!(moved["project"]["was"], "old");
        assert_eq!(moved["project"]["now"], json!(p.revision));
        let now = BTreeMap::from([("project".to_owned(), p.revision.clone())]);
        assert!(moved_revisions(&p, &now).is_empty());
    }

    /// ryueda 15.C: a suggested write read typed: its method and params as
    /// given, a JSON-RPC envelope's other keys let through unread, a fault
    /// pointing at the field.
    #[test]
    fn a_suggestion_reads_typed() {
        use serde_json::json;
        let _ = schemars::schema_for!(Suggested);
        for v in [
            json!({"method": "net.add", "params": {"block": "breakout", "name": "SUGGESTED"}}),
            json!({"method": "board.rules.set", "params": {"board": "buck", "set": ["clearance=0.15mm"]}}),
            json!({"method": "undo"}),
        ] {
            let s: Suggested = crate::input::read(v.clone(), "/suggest").unwrap();
            assert_eq!(serde_json::to_value(&s).unwrap(), v);
        }
        let s: Suggested = crate::input::read(
            json!({"jsonrpc": "2.0", "id": 1, "method": "net.add", "params": {"block": "b", "name": "N"}}),
            "/suggest",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            json!({"method": "net.add", "params": {"block": "b", "name": "N"}})
        );
        let e = crate::input::read::<Suggested>(json!({"params": {}}), "/suggest").unwrap_err();
        assert_eq!(e.details["pointer"], "/suggest/method");
        assert_eq!(e.details["wanted"], "the field");
        let e = crate::input::read::<Suggested>(json!({"method": 7}), "/suggest").unwrap_err();
        assert_eq!(e.details["pointer"], "/suggest/method");
        assert_eq!(e.details["wanted"], "a string");
    }
}
