//! A board between two revisions (design 1035, plan 14.B): its objects by
//! file, counted by kind or listed by key, its DRC, and the marks a
//! compare draws, decided here once so `diff`, `board.scene --compare`
//! and `board render --compare` never disagree. Files are compared as
//! written ([`crate::diff::file`]), so a member this module doesn't name
//! still shows, by JSON pointer.

use super::file::{
    BOARD_FILE, BOARDS, DRAWINGS, HOLES, KEEPOUTS, PLACEMENTS, POURS, RULES_FILE, TRACKS, VIAS,
};
use crate::diff::{changes, file, ids_in, json_at, status};
use ryu_session::fresh::Files;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// A board's object folders: the name `diff` gives their kind, the
/// folder, and an object's reference word (`<board>:<word>/<id>`; a
/// placement's reference is its part's).
pub const KINDS: [(&str, &str, &str); 10] = [
    ("placements", PLACEMENTS, "placement"),
    ("tracks", TRACKS, "track"),
    ("vias", VIAS, "via"),
    ("holes", HOLES, "hole"),
    ("pours", POURS, "pour"),
    ("keepouts", KEEPOUTS, "keepout"),
    ("rooms", super::file::ROOMS, "room"),
    ("drawings", DRAWINGS, "drawing"),
    ("channels", crate::si::channel::CHANNELS, "channel"),
    ("documents", crate::board::document::DOCUMENTS, "document"),
];

/// The reference of the object `stem` in a board's `folder`: a part's by
/// its occurrence.
pub fn object_ref(board: &str, folder: &str, stem: &str) -> Option<String> {
    let (_, _, word) = KINDS.iter().find(|(_, f, _)| *f == folder)?;
    Some(match folder {
        PLACEMENTS => format!("{board}:{}", super::file::occurrence_of(stem)?),
        _ => format!("{board}:{word}/{stem}"),
    })
}

/// The boards on either side, by ID: every folder under `boards/`.
pub fn board_ids(from: &Files, to: &Files) -> BTreeSet<String> {
    let prefix = format!("{BOARDS}/");
    from.keys()
        .chain(to.keys())
        .filter_map(|p| {
            p.strip_prefix(&prefix)?
                .split_once('/')
                .map(|(b, _)| b.to_owned())
        })
        .collect()
}

/// One object of a board, as its file reads on each side.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// As [`KINDS`] names it: `placements`, `tracks`, …
    pub kind: &'static str,
    /// The file's stem: a placement's (`s1.u1`) or an ID.
    pub key: String,
    pub path: String,
    /// `added`, `removed`, `changed`, `invalid`, or `same` (with `all`).
    pub status: &'static str,
    pub from: Option<Value>,
    pub to: Option<Value>,
}

/// `added`, `removed`, `changed`, `invalid` or `same`, as
/// [`crate::diff::file`] says it.
fn status_of(e: &Value) -> &'static str {
    match e["status"].as_str() {
        Some("added") => "added",
        Some("removed") => "removed",
        Some("changed") => "changed",
        Some("invalid") => "invalid",
        _ => "same",
    }
}

/// Every object of board `board` whose file differs between the sides
/// (with `all`, the same too), by kind in [`KINDS`]' order, then by key.
pub fn objects(from: &Files, to: &Files, board: &str, all: bool) -> Vec<Object> {
    let dir = format!("{BOARDS}/{board}");
    let mut out = Vec::new();
    for (kind, folder, _) in KINDS {
        for key in ids_in(from, to, &format!("{dir}/{folder}")) {
            let path = format!("{dir}/{folder}/{key}.json");
            // The same bytes are the same object: nothing parsed (the
            // scale board has fifty thousand of them, plan 14.B's bar).
            if !all && from.get(&path) == to.get(&path) {
                continue;
            }
            let st = status_of(&file(from, to, &path));
            if st == "same" && !all {
                continue;
            }
            out.push(Object {
                kind,
                from: json_at(from, &path),
                to: json_at(to, &path),
                key,
                path,
                status: st,
            });
        }
    }
    out
}

/// Objects counted by kind: `{<kind>: {added, removed, changed}}`, every
/// kind present (an invalid file counts as changed) but channels (ryueda
/// 12.D), documents (20.D) and rooms (16.E), present only when one
/// differs, so no earlier board's answer moves.
pub fn counts(objects: &[Object]) -> Value {
    let mut out = Map::new();
    for (kind, _, _) in KINDS {
        if matches!(kind, "channels" | "documents" | "rooms")
            && !objects.iter().any(|o| o.kind == kind)
        {
            continue;
        }
        let n = |s: &str| {
            objects
                .iter()
                .filter(|o| {
                    o.kind == kind && (o.status == s || (s == "changed" && o.status == "invalid"))
                })
                .count()
        };
        out.insert(
            kind.into(),
            json!({"added": n("added"), "removed": n("removed"), "changed": n("changed")}),
        );
    }
    Value::Object(out)
}

/// The members a placement's place is: what `moved`, `rotated` and
/// `flipped` say.
const PLACED: [&str; 3] = ["at", "rotation_mdeg", "side"];

/// A placement's `at`, `rotation_mdeg` (0 when absent) and `side` (`top`
/// when absent), as written.
fn place(v: Option<&Value>) -> (Value, Value, Value) {
    let get = |k: &str| v.and_then(|v| v.get(k)).cloned();
    (
        get("at").unwrap_or(Value::Null),
        get("rotation_mdeg").unwrap_or(json!(0)),
        get("side").unwrap_or(json!("top")),
    )
}

/// `v` less [`PLACED`].
fn unplaced_members(v: Option<&Value>) -> Option<Value> {
    let mut o = v?.as_object()?.clone();
    for k in PLACED {
        o.remove(k);
    }
    Some(Value::Object(o))
}

/// A changed placement's entry members: `moved {from, to, by}`, `rotated
/// {from, to}`, `flipped {from, to}` when they differ, and every other
/// member that differs, by pointer, in `changes`.
pub fn placement(a: Option<&Value>, b: Option<&Value>) -> Map<String, Value> {
    let mut e = Map::new();
    let ((pa, ra, sa), (pb, rb, sb)) = (place(a), place(b));
    if pa != pb {
        let xy = |p: &Value| [p[0].as_i64().unwrap_or(0), p[1].as_i64().unwrap_or(0)];
        let (f, t) = (xy(&pa), xy(&pb));
        e.insert(
            "moved".into(),
            json!({"from": pa, "to": pb, "by": [t[0] - f[0], t[1] - f[1]]}),
        );
    }
    if ra != rb {
        e.insert("rotated".into(), json!({"from": ra, "to": rb}));
    }
    if sa != sb {
        e.insert("flipped".into(), json!({"from": sa, "to": sb}));
    }
    let mut c = Vec::new();
    changes(
        "",
        unplaced_members(a).as_ref(),
        unplaced_members(b).as_ref(),
        &mut c,
    );
    if !c.is_empty() {
        e.insert("changes".into(), json!(c));
    }
    e
}

/// Whether two sides of a placement differ only in [`PLACED`].
pub fn only_placed(a: Option<&Value>, b: Option<&Value>) -> bool {
    a.is_some() && b.is_some() && unplaced_members(a) == unplaced_members(b) && place(a) != place(b)
}

/// Each top-level member of an object's file that differs, whole, by
/// pointer (`/points`, `/path`): an object's members are one value each.
pub fn top_level(a: Option<&Value>, b: Option<&Value>) -> Vec<Value> {
    let empty = Map::new();
    let (x, y) = (
        a.and_then(Value::as_object).unwrap_or(&empty),
        b.and_then(Value::as_object).unwrap_or(&empty),
    );
    let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
    keys.into_iter()
        .filter(|k| x.get(*k) != y.get(*k))
        .map(|k| {
            let mut c = json!({"at": format!("/{}", k.replace('~', "~0").replace('/', "~1"))});
            if let Some(v) = x.get(k) {
                c["from"] = v.clone();
            }
            if let Some(v) = y.get(k) {
                c["to"] = v.clone();
            }
            c
        })
        .collect()
}

/// Each occurrence's label on a side (its designator, else its path):
/// what a placement's reference names. Empty where the design doesn't
/// flatten.
#[derive(Clone, Debug, Default)]
pub struct Labels {
    pub from: BTreeMap<String, String>,
    pub to: BTreeMap<String, String>,
}

impl Labels {
    /// The occurrence a placement stem `key` names, labelled on the
    /// `from` side or the `to`, else the other, else its path.
    pub fn on(&self, key: &str, from: bool) -> String {
        let occ = super::file::occurrence_of(key).unwrap_or_else(|| key.to_owned());
        let (here, there) = if from {
            (&self.from, &self.to)
        } else {
            (&self.to, &self.from)
        };
        here.get(&occ)
            .or_else(|| there.get(&occ))
            .cloned()
            .unwrap_or(occ)
    }
}

/// An object's reference: its part's owner for a placement
/// (`<board>:<label>`, labelled on the side it is read from: `from` for
/// a removed one, else `to`), else `<board>:<word>/<id>`.
pub fn reference(board: &str, o: &Object, labels: &Labels) -> String {
    match KINDS.iter().find(|(k, _, _)| *k == o.kind) {
        Some(("placements", _, _)) => {
            format!("{board}:{}", labels.on(&o.key, o.status == "removed"))
        }
        Some((_, _, word)) => format!("{board}:{word}/{}", o.key),
        None => format!("{board}:{}", o.key),
    }
}

/// One object as `diff --boards` lists it: `kind` (singular), `key`,
/// `ref`, `file`, `status`, a placement's `occurrence`; added and
/// removed, the side's `net`, `layer` and a via's span (`from`, `to`:
/// the via's members, not the diff's sides); changed, a placement's
/// `moved`, `rotated`, `flipped` and `changes`, another object's
/// top-level members in `changes`; invalid, the sides that don't read.
pub fn entry(board: &str, o: &Object, labels: &Labels) -> Value {
    let word = KINDS
        .iter()
        .find(|(k, _, _)| *k == o.kind)
        .map_or("object", |(_, _, w)| *w);
    let mut e = json!({
        "kind": word,
        "key": o.key,
        "ref": reference(board, o, labels),
        "file": o.path,
        "status": o.status,
    });
    if o.kind == "placements" {
        e["occurrence"] =
            json!(super::file::occurrence_of(&o.key).unwrap_or_else(|| o.key.clone()));
    }
    match o.status {
        "added" | "removed" => {
            let side = if o.status == "added" { &o.to } else { &o.from };
            for k in ["net", "layer", "from", "to"] {
                if let Some(v) = side.as_ref().and_then(|v| v.get(k)) {
                    e[k] = v.clone();
                }
            }
        }
        "changed" if o.kind == "placements" => {
            for (k, v) in placement(o.from.as_ref(), o.to.as_ref()) {
                e[k] = v;
            }
        }
        "changed" => e["changes"] = json!(top_level(o.from.as_ref(), o.to.as_ref())),
        "invalid" => {
            let bad: Vec<&str> = [("from", o.from.is_none()), ("to", o.to.is_none())]
                .into_iter()
                .filter_map(|(s, x)| x.then_some(s))
                .collect();
            e["invalid"] = json!(bad);
        }
        _ => {}
    }
    e
}

/// `{at, from, to}` for one value that differs, each side when present.
fn one_change(at: String, x: Option<&Value>, y: Option<&Value>) -> Value {
    let mut c = json!({ "at": at });
    if let Some(x) = x {
        c["from"] = x.clone();
    }
    if let Some(y) = y {
        c["to"] = y.clone();
    }
    c
}

/// `board.json`'s changes: `outline` and `cutouts` whole, `stackup` by
/// layer (`/stackup/layers/<i>`, each whole), the rest by pointer.
pub fn board_changes(a: Option<&Value>, b: Option<&Value>) -> Vec<Value> {
    let take = |v: Option<&Value>, k: &str| v.and_then(|v| v.get(k)).cloned();
    let less = |v: Option<&Value>| -> Option<Value> {
        let mut o = v?.as_object()?.clone();
        for k in ["outline", "cutouts", "stackup"] {
            o.remove(k);
        }
        Some(Value::Object(o))
    };
    let mut out = Vec::new();
    changes("", less(a).as_ref(), less(b).as_ref(), &mut out);
    for k in ["outline", "cutouts"] {
        let (x, y) = (take(a, k), take(b, k));
        if x != y {
            out.push(one_change(format!("/{k}"), x.as_ref(), y.as_ref()));
        }
    }
    let layers = |v: Option<&Value>| -> Vec<Value> {
        take(v, "stackup")
            .and_then(|s| s.get("layers").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    };
    let (la, lb) = (layers(a), layers(b));
    for i in 0..la.len().max(lb.len()) {
        if la.get(i) != lb.get(i) {
            out.push(one_change(
                format!("/stackup/layers/{i}"),
                la.get(i),
                lb.get(i),
            ));
        }
    }
    // The stackup's members besides its layers, by pointer.
    let rest = |v: Option<&Value>| -> Option<Value> {
        let mut s = take(v, "stackup")?;
        let o = s.as_object_mut()?;
        o.remove("layers");
        (!o.is_empty()).then_some(s)
    };
    changes("/stackup", rest(a).as_ref(), rest(b).as_ref(), &mut out);
    out.sort_by(|x, y| x["at"].as_str().cmp(&y["at"].as_str()));
    out
}

/// `rules.json`'s changes by pointer, less its waivers, and its waivers
/// by ID: `{id, status, code}` (the code from the side it is on).
pub fn rules_changes(a: Option<&Value>, b: Option<&Value>) -> (Vec<Value>, Vec<Value>) {
    let waivers = |v: Option<&Value>| {
        v.and_then(|v| v.get("waivers"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let less = |v: Option<&Value>| {
        v.map(|v| {
            let mut v = v.clone();
            if let Some(o) = v.as_object_mut() {
                o.remove("waivers");
            }
            v
        })
    };
    let mut rest = Vec::new();
    changes("", less(a).as_ref(), less(b).as_ref(), &mut rest);
    let (wa, wb) = (waivers(a), waivers(b));
    let ids: BTreeSet<&String> = wa.keys().chain(wb.keys()).collect();
    let w = ids
        .into_iter()
        .filter_map(|id| {
            let (x, y) = (wa.get(id), wb.get(id));
            let st = status(x.is_some(), y.is_some(), x != y);
            let code = y
                .or(x)
                .and_then(|w| w.get("code"))
                .cloned()
                .unwrap_or(Value::Null);
            (st != "same").then(|| json!({"id": id, "status": st, "code": code}))
        })
        .collect();
    (rest, w)
}

/// `board.json` and `rules.json` as `diff` lists them: `diff::file`'s
/// entry with these changes (`rules.json`'s waivers apart); `None` when
/// the same, unless `all`.
pub fn board_files(
    from: &Files,
    to: &Files,
    board: &str,
    all: bool,
) -> (Option<Value>, Option<Value>) {
    let dir = format!("{BOARDS}/{board}");
    let one = |name: &str, rules: bool| -> Option<Value> {
        let path = format!("{dir}/{name}");
        let mut e = file(from, to, &path);
        if e["status"] == "same" && !all {
            return None;
        }
        if !from.contains_key(&path) && !to.contains_key(&path) {
            return None;
        }
        if e["status"] == "changed" {
            let (a, b) = (json_at(from, &path), json_at(to, &path));
            if rules {
                let (rest, w) = rules_changes(a.as_ref(), b.as_ref());
                e["changes"] = json!(rest);
                e["waivers"] = json!(w);
            } else {
                e["changes"] = json!(board_changes(a.as_ref(), b.as_ref()));
            }
        }
        Some(e)
    };
    (one(BOARD_FILE, false), one(RULES_FILE, true))
}

/// What a board stands on, on one side: its unplaced occurrences, its
/// orphaned placements (by occurrence), and every occurrence's label.
pub type Standing = (BTreeSet<String>, BTreeSet<String>, BTreeMap<String, String>);

/// Board `b`'s [`Standing`] in `p`, as `board show` judges it; `None`
/// when its file doesn't read or its design doesn't flatten.
pub fn standing(p: &crate::project::Project, b: &super::load::BoardFiles) -> Option<Standing> {
    let file = b.board.item.as_ref().ok()?;
    let (_, occs) = super::occ::occurrences(p, &file.design).ok()?;
    let unplaced = occs
        .iter()
        .filter(|o| o.footprint_ref.is_some())
        .filter(|o| {
            b.placements
                .get(&o.reference)
                .and_then(|l| l.item.as_ref().ok())
                .is_none()
        })
        .map(|o| o.reference.clone())
        .collect();
    let orphans = b
        .placements
        .keys()
        .filter(|k| !occs.iter().any(|o| &o.reference == *k))
        .cloned()
        .collect();
    let labels = occs
        .iter()
        .map(|o| (o.reference.clone(), o.label().to_owned()))
        .collect();
    Some((unplaced, orphans, labels))
}

/// What a change brought: `unplaced` (`[{occurrence, label}]`) and
/// `orphaned` (occurrences), each new on `now`.
pub fn stood(then: &Standing, now: &Standing) -> Value {
    let unplaced: Vec<Value> = now
        .0
        .difference(&then.0)
        .map(|o| json!({"occurrence": o, "label": now.2.get(o).cloned().unwrap_or_else(|| o.clone())}))
        .collect();
    json!({
        "unplaced": unplaced,
        "orphaned": now.1.difference(&then.1).collect::<Vec<_>>(),
    })
}

/// A board as a revision has it (plan 14.B): its check and its scene's
/// owners, built once per revision and board
/// ([`crate::session::Session::board_at`]).
pub struct BoardAt {
    pub check: std::sync::Arc<super::drc::BoardCheck>,
    pub owners: std::sync::Arc<Vec<super::scene::Owner>>,
}

/// A board's check on one side: absent (`None`) when the side hasn't the
/// board, its error when it doesn't check there.
pub type Checked =
    Option<std::result::Result<std::sync::Arc<super::drc::BoardCheck>, crate::error::Error>>;

/// Each board's [`Checked`] on each side, by board ID.
#[derive(Default)]
pub struct Checks {
    pub from: BTreeMap<String, Checked>,
    pub to: BTreeMap<String, Checked>,
    /// Each board's scene owners on each side, when `layers` are asked
    /// (ryupdm 9.A); absent for a board the side hasn't or can't build.
    pub from_owners: BTreeMap<String, std::sync::Arc<Vec<super::scene::Owner>>>,
    pub to_owners: BTreeMap<String, std::sync::Arc<Vec<super::scene::Owner>>>,
}

/// A finding as `--drc` lists it.
fn brief(f: &super::drc::Finding) -> Value {
    json!({"id": f.id, "code": f.code, "severity": f.severity, "refs": f.refs,
           "message": f.message, "waived": f.waived.is_some()})
}

/// `--drc` for one board: findings `appeared` and `gone` by ID (each the
/// side's own), nets `opened` and `closed` (open on one side and not the
/// other), and `unchecked: {from|to: error}` for a side that doesn't
/// check. An absent side reads as nothing found and nothing open.
///
/// Every finding of each side is compared, those past DRC's cap too
/// (#2853): one the cap cut on one side only neither appeared nor went.
/// The answer's own lists are then cut to [`super::drc::CAP`] of a code,
/// and `truncated: {appeared|gone: {code: count}}` says what was left out.
pub fn drc(from: &Checked, to: &Checked) -> Value {
    use super::drc::Finding;
    use std::sync::Arc;
    let found = |c: &Checked| -> BTreeMap<String, Arc<Finding>> {
        match c {
            Some(Ok(c)) => c
                .uncapped()
                .iter()
                .map(|f| (f.id.clone(), f.clone()))
                .collect(),
            _ => BTreeMap::new(),
        }
    };
    let open = |c: &Checked| -> BTreeSet<String> {
        match c {
            Some(Ok(c)) => c.conn.report.opens.iter().map(|o| o.net.clone()).collect(),
            _ => BTreeSet::new(),
        }
    };
    let (fa, fb) = (found(from), found(to));
    let (oa, ob) = (open(from), open(to));
    let mut truncated = Map::new();
    // The findings of `l` that `other` hasn't, by ID.
    let mut only =
        |name: &str, l: &BTreeMap<String, Arc<Finding>>, other: &BTreeMap<String, Arc<Finding>>| {
            let mut list: Vec<Arc<Finding>> = l
                .iter()
                .filter(|(k, _)| !other.contains_key(*k))
                .map(|(_, f)| f.clone())
                .collect();
            let cut: BTreeMap<String, usize> = super::drc::cap(&mut list)
                .into_iter()
                .map(|(code, t)| (code, t.count))
                .collect();
            if !cut.is_empty() {
                truncated.insert(name.into(), json!(cut));
            }
            list.iter().map(|f| brief(f)).collect::<Vec<Value>>()
        };
    let appeared = only("appeared", &fb, &fa);
    let gone = only("gone", &fa, &fb);
    let mut v = json!({
        "appeared": appeared,
        "gone": gone,
        "opened": ob.difference(&oa).collect::<Vec<_>>(),
        "closed": oa.difference(&ob).collect::<Vec<_>>(),
    });
    if !truncated.is_empty() {
        v["truncated"] = Value::Object(truncated);
    }
    let mut bad = Map::new();
    for (side, c) in [("from", from), ("to", to)] {
        if let Some(Err(e)) = c {
            bad.insert(side.into(), json!(e));
        }
    }
    if !bad.is_empty() {
        v["unchecked"] = Value::Object(bad);
    }
    v
}

/// `diff`'s `boards` section (plan 14.B): each board that differs (every
/// board with `all` or `drc`; only `opts.board` when named), with its
/// counts, `board.json`'s and `rules.json`'s entries, its objects with
/// `boards` or `board`, the occurrences it left unplaced and orphaned,
/// and its DRC with `drc`. `None` when no side has a board, or none
/// differs and none was asked for, so a project whose boards didn't
/// change diffs as it did before.
pub fn section(
    from: &crate::diff::Side,
    to: &crate::diff::Side,
    opts: &crate::diff::Options,
    checks: &Checks,
) -> Option<Value> {
    let ids = board_ids(from.files, to.files);
    if ids.is_empty() {
        return None;
    }
    let asked = opts.boards || opts.board.is_some() || opts.drc;
    let only = opts.board.as_ref().map(|b| {
        super::cmd::find(to.project, b)
            .or_else(|_| super::cmd::find(from.project, b))
            .map(|x| x.id.to_string())
            .unwrap_or_else(|_| b.clone())
    });
    let list = opts.boards || only.is_some();
    let mut out = Vec::new();
    for id in &ids {
        if only.as_ref().is_some_and(|o| o != id) {
            continue;
        }
        let objs = objects(from.files, to.files, id, opts.all);
        let (board, rules) = board_files(from.files, to.files, id, opts.all);
        let prefix = format!("{BOARDS}/{id}/");
        let here = |f: &Files| f.keys().any(|p| p.starts_with(&prefix));
        let changed = objs.iter().any(|o| o.status != "same")
            || board.as_ref().is_some_and(|e| e["status"] != "same")
            || rules.as_ref().is_some_and(|e| e["status"] != "same");
        let st = status(here(from.files), here(to.files), changed);
        if st == "same" && !(opts.all || opts.drc || only.is_some()) {
            continue;
        }
        let path = format!("{prefix}{BOARD_FILE}");
        let name = [json_at(to.files, &path), json_at(from.files, &path)]
            .into_iter()
            .flatten()
            .find_map(|v| v.get("name").and_then(Value::as_str).map(str::to_owned));
        let parsed = crate::id::Id::parse(id, "board").ok();
        let stand = |s: &crate::diff::Side| {
            parsed
                .as_ref()
                .and_then(|i| s.project.boards.get(i))
                .and_then(|b| standing(s.project, b))
        };
        let (sa, sb) = (stand(from), stand(to));
        let labels = Labels {
            from: sa.as_ref().map(|s| s.2.clone()).unwrap_or_default(),
            to: sb.as_ref().map(|s| s.2.clone()).unwrap_or_default(),
        };
        let layers = (opts.drc && opts.layers).then(|| {
            let none: Vec<super::scene::Owner> = Vec::new();
            let now = checks.to_owners.get(id).map_or(&none, |o| &**o);
            let then = checks.from_owners.get(id).map_or(&none, |o| &**o);
            changed_layers(id, &objs, &labels, now, then, board.as_ref())
        });
        let mut e = json!({
            "board": id,
            "ref": format!("board/{id}"),
            "name": name,
            "status": st,
            "counts": counts(&objs),
        });
        if let Some(b) = board {
            e["board_file"] = b;
        }
        if let Some(r) = rules {
            e["rules"] = r;
        }
        if let Some(l) = layers {
            e["layers"] = json!(l);
        }
        if list {
            e["objects"] = json!(
                objs.iter()
                    .map(|o| entry(id, o, &labels))
                    .collect::<Vec<_>>()
            );
        }
        if sa.is_some() || sb.is_some() {
            let empty = Standing::default();
            let s = stood(sa.as_ref().unwrap_or(&empty), sb.as_ref().unwrap_or(&empty));
            e["unplaced"] = s["unplaced"].clone();
            e["orphaned"] = s["orphaned"].clone();
        }
        if opts.drc {
            let none: Checked = None;
            e["drc"] = drc(
                checks.from.get(id).unwrap_or(&none),
                checks.to.get(id).unwrap_or(&none),
            );
        }
        out.push(e);
    }
    (asked || !out.is_empty()).then(|| json!(out))
}

/// The project's presets (`presets/*.json`) that differ, as
/// [`crate::diff::folder`] lists a folder; `None` when none does.
pub fn presets(from: &Files, to: &Files, all: bool) -> Option<Value> {
    let list = crate::diff::folder(from, to, super::preset::PRESETS, all);
    (!list.is_empty()).then(|| json!(list))
}

/// `check --against`'s boards: each board's `board`, `name` and `drc`.
pub fn brief_section(boards: &Value) -> Value {
    json!(
        boards
            .as_array()
            .map(|l| l
                .iter()
                .map(|b| json!({"board": b["board"], "name": b["name"], "drc": b["drc"]}))
                .collect::<Vec<_>>())
            .unwrap_or_default()
    )
}

/// How a working owner is marked against a revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    Added,
    Changed,
    Moved,
}

impl Mark {
    pub fn name(self) -> &'static str {
        match self {
            Mark::Added => "added",
            Mark::Changed => "changed",
            Mark::Moved => "moved",
        }
    }
}

/// What a compare counts: objects, as `diff` counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Counts {
    pub added: usize,
    pub changed: usize,
    pub moved: usize,
    pub removed: usize,
}

/// A board's compare, decided once (plan 14.B): each working owner's
/// mark, the revision's owners drawn as ghosts, and each moved part's
/// leader (its reference, from, to), sorted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compare {
    pub marks: BTreeMap<String, Mark>,
    pub ghosts: BTreeSet<String>,
    pub leaders: Vec<(String, [i64; 2], [i64; 2])>,
    pub counts: Counts,
}

/// The owners of `list` (sorted by reference) that `r` names: `r` itself
/// and every owner under it (`r/…`, `r#…`).
fn under<'a>(
    list: &'a [super::scene::Owner],
    r: &'a str,
) -> impl Iterator<Item = &'a super::scene::Owner> {
    let start = list.partition_point(|o| o.reference.as_str() < r);
    list[start..]
        .iter()
        .take_while(move |o| o.reference.starts_with(r))
        .filter(move |o| {
            let rest = &o.reference[r.len()..];
            rest.is_empty() || rest.starts_with('/') || rest.starts_with('#')
        })
}

/// The compare of board `board`: its `objects` that changed, `now` the
/// working owners and `then` the revision's (both sorted by reference),
/// `board_file` `board.json`'s entry ([`board_files`]) when it changed.
/// An object added marks its owners `added`; changed, `changed`, or
/// `moved` for a placement that only moved; removed, its old owners are
/// ghosts. A changed track, via, hole, keepout or drawing ghosts its old
/// owners, as a moved placement does (with a leader when its `at`
/// moved); a changed pour only with `old_fills`. A pour whose file is
/// the same but whose fill (owner hash) differs is `changed`; a moved
/// outline marks and ghosts `<board>:outline`. Counts are objects'.
pub fn compare(
    board: &str,
    objects: &[Object],
    labels: &Labels,
    now: &[super::scene::Owner],
    then: &[super::scene::Owner],
    board_file: Option<&Value>,
    old_fills: bool,
) -> Compare {
    let mut c = Compare::default();
    let mark = |c: &mut Compare, r: &str, m: Mark| {
        for o in under(now, r) {
            c.marks.entry(o.reference.clone()).or_insert(m);
        }
    };
    let ghost = |c: &mut Compare, r: &str| {
        for o in under(then, r) {
            c.ghosts.insert(o.reference.clone());
        }
    };
    for o in objects {
        let placement_object = o.kind == "placements";
        let (r_now, r_then) = if placement_object {
            (
                format!("{board}:{}", labels.on(&o.key, false)),
                format!("{board}:{}", labels.on(&o.key, true)),
            )
        } else {
            let r = reference(board, o, labels);
            (r.clone(), r)
        };
        match o.status {
            "added" => {
                mark(&mut c, &r_now, Mark::Added);
                c.counts.added += 1;
            }
            "removed" => {
                ghost(&mut c, &r_then);
                c.counts.removed += 1;
            }
            "changed" if placement_object => {
                let moved = only_placed(o.from.as_ref(), o.to.as_ref());
                mark(
                    &mut c,
                    &r_now,
                    if moved { Mark::Moved } else { Mark::Changed },
                );
                if moved {
                    c.counts.moved += 1;
                } else {
                    c.counts.changed += 1;
                }
                let e = placement(o.from.as_ref(), o.to.as_ref());
                if e.contains_key("moved") || e.contains_key("rotated") || e.contains_key("flipped")
                {
                    ghost(&mut c, &r_then);
                }
                if let Some(m) = e.get("moved") {
                    let xy = |v: &Value| [v[0].as_i64().unwrap_or(0), v[1].as_i64().unwrap_or(0)];
                    c.leaders
                        .push((r_now.clone(), xy(&m["from"]), xy(&m["to"])));
                }
            }
            "changed" => {
                mark(&mut c, &r_now, Mark::Changed);
                c.counts.changed += 1;
                if o.kind != "pours" || old_fills {
                    ghost(&mut c, &r_then);
                }
            }
            _ => {}
        }
    }
    // Pours whose file is the same but whose fill differs.
    let filed: BTreeSet<String> = objects
        .iter()
        .filter(|o| o.kind == "pours")
        .map(|o| format!("{board}:pour/{}", o.key))
        .collect();
    let prefix = format!("{board}:pour/");
    for o in now
        .iter()
        .filter(|o| o.reference.starts_with(&prefix) && !filed.contains(&o.reference))
    {
        let was = then
            .binary_search_by(|t| t.reference.cmp(&o.reference))
            .ok()
            .map(|i| &then[i]);
        if was.is_some_and(|w| w.hash != o.hash) {
            c.marks.insert(o.reference.clone(), Mark::Changed);
            c.counts.changed += 1;
            if old_fills {
                c.ghosts.insert(o.reference.clone());
            }
        }
    }
    let outline_moved = board_file
        .and_then(|e| e["changes"].as_array())
        .is_some_and(|l| {
            l.iter()
                .any(|x| matches!(x["at"].as_str(), Some("/outline") | Some("/cutouts")))
        });
    if outline_moved {
        let r = format!("{board}:outline");
        mark(&mut c, &r, Mark::Changed);
        ghost(&mut c, &r);
        c.counts.changed += 1;
    }
    c.leaders.sort();
    c
}

/// The layers a board's change shows on (ryupdm 9.A), by name: those of
/// every working owner [`compare`] marks and of every owner of the
/// revision it ghosts, a changed pour's old fill among them. What the
/// hosted service draws before and after.
pub fn changed_layers(
    board: &str,
    objects: &[Object],
    labels: &Labels,
    now: &[super::scene::Owner],
    then: &[super::scene::Owner],
    board_file: Option<&Value>,
) -> BTreeSet<String> {
    let c = compare(board, objects, labels, now, then, board_file, true);
    let mut out = BTreeSet::new();
    let mut take = |list: &[super::scene::Owner], r: &str| {
        if let Ok(i) = list.binary_search_by(|o| o.reference.as_str().cmp(r)) {
            out.extend(list[i].layers.keys().cloned());
        }
    };
    for r in c.marks.keys() {
        take(now, r);
    }
    for r in &c.ghosts {
        take(then, r);
    }
    out
}

/// A dash's length and the gap after it: ghosts and leaders (plan 14.B).
pub const DASH_NM: i64 = 400_000;
pub const GAP_NM: i64 = 250_000;
/// A ghost's or leader's width.
pub const PEN_NM: i64 = 100_000;

/// One dash: its two ends, in nanometres.
pub type Dash = ([i64; 2], [i64; 2]);

/// The dashes along `points` (back to the first when `closed`), from the
/// first point on: [`DASH_NM`] on, [`GAP_NM`] off, each a straight
/// piece; a dash that turns a corner is cut there and goes on along the
/// next edge. Ends are rounded to the nanometre.
pub fn dashes(points: &[[i64; 2]], closed: bool) -> Vec<Dash> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let edges = if closed { n } else { n - 1 };
    let period = (DASH_NM + GAP_NM) as f64;
    let mut out = Vec::new();
    // Along the whole path, at the edge's start.
    let mut walked = 0.0_f64;
    for i in 0..edges {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
        let len = (dx * dx + dy * dy).sqrt();
        if len == 0.0 {
            continue;
        }
        let at = |t: f64| -> [i64; 2] {
            let f = (t / len).clamp(0.0, 1.0);
            [
                a[0] + (dx * f).round() as i64,
                a[1] + (dy * f).round() as i64,
            ]
        };
        // The first period that reaches into this edge.
        let mut k = (walked / period).floor();
        loop {
            let on = k * period - walked;
            if on >= len {
                break;
            }
            let off = on + DASH_NM as f64;
            if off > 0.0 {
                let (s, e) = (on.max(0.0), off.min(len));
                if e > s {
                    out.push((at(s), at(e)));
                }
            }
            k += 1.0;
        }
        walked += len;
    }
    out
}

/// A ghost's dashes by layer: each ring of each polygon of the revision's
/// owner `o`.
pub fn ghost_dashes(o: &super::scene::Owner) -> Vec<(String, Vec<Dash>)> {
    o.layers
        .iter()
        .map(|(l, polys)| {
            let mut d = Vec::new();
            for p in polys.iter() {
                for ring in std::iter::once(&p.outer).chain(&p.holes) {
                    let pts: Vec<[i64; 2]> = ring.iter().map(|q| [q.x, q.y]).collect();
                    d.extend(dashes(&pts, true));
                }
            }
            (l.clone(), d)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_session::fresh::Files;

    /// Files from `(path, json)` pairs, as a revision holds them.
    pub(crate) fn files(list: &[(&str, serde_json::Value)]) -> Files {
        list.iter()
            .map(|(p, v)| {
                (
                    (*p).to_string(),
                    crate::canonical::to_string(v).into_bytes().into(),
                )
            })
            .collect()
    }

    #[test]
    fn objects_are_files_counted_by_kind() {
        let a = files(&[
            (
                "boards/b/board.json",
                json!({"kind": "ryueda.board", "name": "B"}),
            ),
            (
                "boards/b/tracks/t1.json",
                json!({"net": "a", "width_nm": 1}),
            ),
            (
                "boards/b/tracks/t2.json",
                json!({"net": "a", "width_nm": 1}),
            ),
            ("boards/b/vias/v1.json", json!({"net": "a"})),
        ]);
        let b = files(&[
            (
                "boards/b/board.json",
                json!({"kind": "ryueda.board", "name": "B"}),
            ),
            (
                "boards/b/tracks/t1.json",
                json!({"net": "a", "width_nm": 2}),
            ),
            (
                "boards/b/tracks/t3.json",
                json!({"net": "a", "width_nm": 1}),
            ),
            ("boards/b/vias/v1.json", json!({"net": "a"})),
        ]);
        let objs = objects(&a, &b, "b", false);
        let got: Vec<(&str, &str, &str)> = objs
            .iter()
            .map(|o| (o.kind, o.key.as_str(), o.status))
            .collect();
        assert_eq!(
            got,
            [
                ("tracks", "t1", "changed"),
                ("tracks", "t2", "removed"),
                ("tracks", "t3", "added")
            ]
        );
        let c = counts(&objs);
        assert_eq!(c["tracks"], json!({"added": 1, "removed": 1, "changed": 1}));
        assert_eq!(c["vias"], json!({"added": 0, "removed": 0, "changed": 0}));
        // Channels (ryueda 12.D) and documents (20.D) only when one differs:
        // no earlier answer moves.
        assert_eq!(c.get("channels"), None);
        assert_eq!(c.get("documents"), None);
        assert_eq!(board_ids(&a, &b), BTreeSet::from(["b".to_string()]));
        assert_eq!(objects(&a, &b, "b", true).len(), 4);
    }

    #[test]
    fn a_placement_says_moved_rotated_flipped_and_its_other_members() {
        let a = json!({"kind": "ryueda.placement", "format": 1, "at": [1000, 2000]});
        let b = json!({"kind": "ryueda.placement", "format": 2, "at": [3000, 2000],
                       "rotation_mdeg": 90000, "side": "bottom", "group": "pwr"});
        let e = Value::Object(placement(Some(&a), Some(&b)));
        assert_eq!(
            e["moved"],
            json!({"from": [1000, 2000], "to": [3000, 2000], "by": [2000, 0]})
        );
        assert_eq!(e["rotated"], json!({"from": 0, "to": 90000}));
        assert_eq!(e["flipped"], json!({"from": "top", "to": "bottom"}));
        let at: Vec<&str> = e["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["at"].as_str().unwrap())
            .collect();
        assert_eq!(at, ["/format", "/group"]);
        assert!(!only_placed(Some(&a), Some(&b)));
        // Only the place: a move alone.
        let c = json!({"kind": "ryueda.placement", "format": 1, "at": [1000, 5000]});
        assert!(only_placed(Some(&a), Some(&c)));
        assert!(
            Value::Object(placement(Some(&a), Some(&c)))
                .get("rotated")
                .is_none()
        );
    }

    #[test]
    fn an_object_lists_its_top_level_members_whole() {
        let a = json!({"net": "a", "layer": "top", "width_nm": 250000, "points": [[0, 0], [1, 0]]});
        let b = json!({"net": "a", "layer": "top", "width_nm": 300000,
                       "path": {"start": [0, 0], "edges": [{"type": "line", "to": [2, 0]}]}, "locked": true});
        let c = top_level(Some(&a), Some(&b));
        let at: Vec<&str> = c.iter().map(|x| x["at"].as_str().unwrap()).collect();
        assert_eq!(at, ["/locked", "/path", "/points", "/width_nm"]);
        assert_eq!(c[1]["to"]["edges"][0]["to"], json!([2, 0]));
        let o = Object {
            kind: "tracks",
            key: "t1".into(),
            path: "boards/b/tracks/t1.json".into(),
            status: "added",
            from: None,
            to: Some(a.clone()),
        };
        let e = entry("b", &o, &Labels::default());
        assert_eq!(e["ref"], "b:track/t1");
        assert_eq!(e["kind"], "track");
        assert_eq!(e["net"], "a");
        assert_eq!(e["layer"], "top");
        // A placement is named by its part's label, from the side it is on.
        let p = Object {
            kind: "placements",
            key: "s1.u1".into(),
            path: "boards/b/placements/s1.u1.json".into(),
            status: "removed",
            from: Some(json!({"at": [0, 0]})),
            to: None,
        };
        let labels = Labels {
            from: [("s1/u1".to_string(), "U1".to_string())].into(),
            to: Default::default(),
        };
        let e = entry("b", &p, &labels);
        assert_eq!(e["ref"], "b:U1");
        assert_eq!(e["occurrence"], "s1/u1");
        assert_eq!(entry("b", &p, &Labels::default())["ref"], "b:s1/u1");
    }

    #[test]
    fn the_board_file_reads_outlines_whole_and_stackups_by_layer() {
        let a = json!({"name": "B", "outline": {"start": [0, 0], "edges": [{"type": "line", "to": [1, 0]}]},
                       "stackup": {"layers": [{"copper": "top"}, {"core": 1}]}});
        let b = json!({"name": "C", "outline": {"start": [0, 0], "edges": [{"type": "line", "to": [2, 0]}]},
                       "stackup": {"layers": [{"copper": "top"}, {"core": 2}]}});
        let c = board_changes(Some(&a), Some(&b));
        let at: Vec<&str> = c.iter().map(|x| x["at"].as_str().unwrap()).collect();
        assert_eq!(at, ["/name", "/outline", "/stackup/layers/1"]);
        let r1 =
            json!({"defaults": {"clearance_nm": 1}, "waivers": {"w1": {"code": "drc_clearance"}}});
        let r2 = json!({"defaults": {"clearance_nm": 2}, "waivers": {"w2": {"code": "drc_drill"}}});
        let (rest, w) = rules_changes(Some(&r1), Some(&r2));
        assert_eq!(rest[0]["at"], "/defaults/clearance_nm");
        assert_eq!(
            w,
            vec![
                json!({"id": "w1", "status": "removed", "code": "drc_clearance"}),
                json!({"id": "w2", "status": "added", "code": "drc_drill"}),
            ]
        );
        // A stackup added whole reads by layer too.
        let none = json!({"name": "B"});
        let c = board_changes(Some(&none), Some(&a));
        let at: Vec<&str> = c.iter().map(|x| x["at"].as_str().unwrap()).collect();
        assert_eq!(at, ["/outline", "/stackup/layers/0", "/stackup/layers/1"]);
    }

    #[test]
    fn an_occurrence_added_is_unplaced_and_one_removed_orphans_its_placement() {
        // Every occurrence placed on a 5 mm grid (board/shapes.rs's fixture).
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let (unplaced, orphans, labels) =
            standing(&p, &p.boards[&id]).expect("the design flattens");
        assert!(unplaced.is_empty() && orphans.is_empty());
        assert!(!labels.is_empty());
        let then: Standing = (BTreeSet::new(), BTreeSet::new(), labels.clone());
        let now: Standing = (
            BTreeSet::from(["s1/r9".to_string()]),
            BTreeSet::from(["s1/c3".to_string()]),
            BTreeMap::from([("s1/r9".to_string(), "R9".to_string())]),
        );
        let s = stood(&then, &now);
        assert_eq!(
            s["unplaced"],
            json!([{"occurrence": "s1/r9", "label": "R9"}])
        );
        assert_eq!(s["orphaned"], json!(["s1/c3"]));
        assert_eq!(stood(&now, &now), json!({"unplaced": [], "orphaned": []}));
    }

    #[test]
    fn drc_says_findings_appeared_and_gone_and_nets_opened_and_closed() {
        use std::sync::Arc;
        type Fixture = fn() -> (
            tempfile::TempDir,
            crate::project::Project,
            crate::board::load::BoardFiles,
        );
        let check = |f: Fixture| {
            let (_d, p, b) = f();
            Arc::new(crate::board::drc::check(&p, &b).unwrap())
        };
        let a = check(crate::board::shapes::tests::via_in_pour);
        let b = check(crate::board::shapes::tests::via_in_pour_moved);
        let d = drc(&Some(Ok(a.clone())), &Some(Ok(b.clone())));
        let ids = |v: &Value| -> BTreeSet<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|f| f["id"].as_str().unwrap().to_owned())
                .collect()
        };
        let fa: BTreeSet<String> = a.findings.iter().map(|f| f.id.clone()).collect();
        let fb: BTreeSet<String> = b.findings.iter().map(|f| f.id.clone()).collect();
        assert_eq!(ids(&d["appeared"]), &fb - &fa);
        assert_eq!(ids(&d["gone"]), &fa - &fb);
        // The same check on both sides: nothing.
        let same = drc(&Some(Ok(a.clone())), &Some(Ok(a.clone())));
        assert_eq!(
            same,
            json!({"appeared": [], "gone": [], "opened": [], "closed": []})
        );
        // The board added: every finding of the new side appeared, its
        // open nets opened.
        let added = drc(&None, &Some(Ok(a.clone())));
        assert_eq!(ids(&added["appeared"]), fa);
        // A side that doesn't check says so.
        let e = crate::error::Error::new(crate::error::Code::NotFound, "x");
        let bad = drc(&Some(Err(e)), &Some(Ok(b)));
        assert!(bad["unchecked"]["from"].is_object());
    }

    fn owner(r: &str, hash: &str) -> crate::board::scene::Owner {
        crate::board::scene::Owner {
            reference: r.into(),
            kind: crate::board::scene::kind_of(r),
            net: None,
            layers: BTreeMap::new(),
            bbox: [0, 0, 1, 1],
            hash: hash.into(),
        }
    }

    #[test]
    fn marks_follow_files_and_pours_follow_their_fill() {
        let then = vec![
            owner("b:C7", "c"),
            owner("b:C7/1", "c1"),
            owner("b:C70", "x"),
            owner("b:outline", "o"),
            owner("b:pour/p1", "f1"),
            owner("b:pour/p2", "g1"),
            owner("b:track/t1", "t"),
            owner("b:via/v9", "v"),
        ];
        let now = vec![
            owner("b:C7", "c'"),
            owner("b:C7/1", "c1'"),
            owner("b:C70", "x"),
            owner("b:outline", "o"),
            owner("b:pour/p1", "f2"),
            owner("b:pour/p2", "g1"),
            owner("b:track/t1", "t'"),
            owner("b:via/v1", "w"),
        ];
        let place = |x: i64| json!({"kind": "ryueda.placement", "format": 1, "at": [x, 0]});
        let objs = vec![
            Object {
                kind: "placements",
                key: "s1.c7".into(),
                path: "p".into(),
                status: "changed",
                from: Some(place(0)),
                to: Some(place(2_000_000)),
            },
            Object {
                kind: "tracks",
                key: "t1".into(),
                path: "t".into(),
                status: "changed",
                from: Some(json!({"width_nm": 1})),
                to: Some(json!({"width_nm": 2})),
            },
            Object {
                kind: "vias",
                key: "v1".into(),
                path: "v".into(),
                status: "added",
                from: None,
                to: Some(json!({})),
            },
            Object {
                kind: "vias",
                key: "v9".into(),
                path: "w".into(),
                status: "removed",
                from: Some(json!({})),
                to: None,
            },
        ];
        let labels = Labels {
            from: BTreeMap::from([("s1/c7".into(), "C7".into())]),
            to: BTreeMap::from([("s1/c7".into(), "C7".into())]),
        };
        let c = compare("b", &objs, &labels, &now, &then, None, false);
        assert_eq!(c.marks["b:C7"], Mark::Moved);
        assert_eq!(c.marks["b:C7/1"], Mark::Moved);
        assert!(!c.marks.contains_key("b:C70"), "C70 isn't under C7");
        assert_eq!(c.marks["b:track/t1"], Mark::Changed);
        assert_eq!(c.marks["b:via/v1"], Mark::Added);
        assert_eq!(c.marks["b:pour/p1"], Mark::Changed, "its fill moved");
        assert!(!c.marks.contains_key("b:pour/p2"));
        assert_eq!(
            c.ghosts,
            BTreeSet::from([
                "b:C7".to_string(),
                "b:C7/1".into(),
                "b:track/t1".into(),
                "b:via/v9".into()
            ])
        );
        assert_eq!(
            c.leaders,
            vec![("b:C7".to_string(), [0, 0], [2_000_000, 0])]
        );
        assert_eq!(
            c.counts,
            Counts {
                added: 1,
                changed: 2,
                moved: 1,
                removed: 1
            }
        );
        // With old fills asked for, the pour's old fill is a ghost too.
        let with = compare("b", &objs, &labels, &now, &then, None, true);
        assert!(with.ghosts.contains("b:pour/p1"));
        // The outline moved: marked and ghosted.
        let e = json!({"changes": [{"at": "/outline"}]});
        let o = compare("b", &[], &labels, &now, &then, Some(&e), false);
        assert_eq!(o.marks["b:outline"], Mark::Changed);
        assert!(o.ghosts.contains("b:outline"));
        // The outline and p1's fill, which still differs.
        assert_eq!(o.counts.changed, 2);
    }

    #[test]
    fn a_ring_dashes_four_tenths_on_a_quarter_off() {
        let square = [
            [0, 0],
            [1_300_000, 0],
            [1_300_000, 1_300_000],
            [0, 1_300_000],
        ];
        let d = dashes(&square, true);
        // 5.2 mm of perimeter, 0.65 mm a period: eight dashes.
        assert_eq!(d.len(), 8);
        assert_eq!(d[0], ([0, 0], [400_000, 0]));
        assert_eq!(d[1], ([650_000, 0], [1_050_000, 0]));
        // Each 1.3 mm edge holds exactly two periods, so no dash turns a corner.
        assert_eq!(d[2], ([1_300_000, 0], [1_300_000, 400_000]));
        let line = dashes(&[[0, 0], [1_000_000, 0]], false);
        assert_eq!(
            line,
            vec![([0, 0], [400_000, 0]), ([650_000, 0], [1_000_000, 0])]
        );
        // A corner inside a dash cuts it there and goes on.
        let bent = dashes(&[[0, 0], [300_000, 0], [300_000, 1_000_000]], false);
        assert_eq!(bent[0], ([0, 0], [300_000, 0]));
        assert_eq!(bent[1], ([300_000, 0], [300_000, 100_000]));
    }
}
