//! Recorded reviews (design 1144, ryueda 12.F): `review/<id>.json`, kind
//! `ryueda.review`. A review's author, the revisions it looked at, and its
//! findings by ID, so two branches' reviews merge finding by finding.
//! Each finding's references are stable references (`<block>/<object>`),
//! so it follows its object through renames; one whose references no
//! longer resolve is `review_stale` in `check`.

use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::library::Loaded;
use crate::project::Project;
use crate::session::Session;
use crate::source::{Kind, Source, join};
use crate::write::{Writes, commit, new_id};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The folder reviews (and, below it, checklists) live in.
pub const REVIEW: &str = "review";
pub const KIND: &str = "ryueda.review";
/// The newest format read. A review is written at 2 only when a finding
/// was adopted from a check (`from`) or the review has a `verdict`
/// (ryueda 22.F); otherwise at 1, so its bytes don't change
/// (`conn::format_of`).
pub const FORMAT: u64 = 2;

/// A finding's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    Resolved,
    Waived,
}

/// A recorded finding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recorded {
    pub code: Code,
    pub severity: Severity,
    pub refs: Vec<String>,
    pub message: String,
    pub status: Status,
    /// Why it was resolved or waived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The check finding it was adopted from (ryueda 22.F): it clears
    /// when that check stops reporting it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Adopted>,
}

/// A check's finding a recorded one was adopted from: the check
/// (`erc`, `review`, `drc`, `si`, `pi`, `sim`), the finding's ID there,
/// and, for a board's finding, the board it was found on, so it is read
/// on that board whichever the review reads (PR #2036's review).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adopted {
    pub check: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
}

/// A review's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictValue {
    Ready,
    ReadyWithChanges,
    NotReady,
}

/// A review's verdict (ryueda 22.F): its value, a summary, the
/// revisions it was given at (`project`, `board:<id>`, as `revisions`),
/// and its place among the design's verdicts (`order`: one more than the
/// highest when it was given), so a newer stale verdict outranks an
/// older one whatever their reviews' IDs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    pub value: VerdictValue,
    pub summary: String,
    pub revision: BTreeMap<String, String>,
    #[serde(default)]
    pub order: u64,
}

impl VerdictValue {
    pub fn parse(text: &str) -> Result<VerdictValue> {
        serde_json::from_value(json!(text)).map_err(|_| {
            Error::new(
                Code::InvalidParam,
                format!("a verdict is ready, ready_with_changes or not_ready, not {text}"),
            )
            .with("param", "verdict")
            .with("known", ["ready", "ready_with_changes", "not_ready"])
        })
    }
}

/// The revisions `r` names (`project`, and `board:<id>` when it has a
/// board) as they are now: the project's without the recorded reviews
/// ([`Project::reviewed`]), so a verdict doesn't stale itself.
fn revisions_now(p: &Project, r: &Review) -> BTreeMap<String, String> {
    r.revisions
        .keys()
        .filter_map(|k| {
            if k == "project" {
                return Some((k.clone(), p.reviewed.clone()));
            }
            let b = Id::parse(k.strip_prefix("board:")?, "board").ok()?;
            Some((k.clone(), p.boards.get(&b)?.revision.clone()))
        })
        .collect()
}

/// Whether `v`, given on `r`, was given at revisions no longer current.
fn stale(p: &Project, r: &Review, v: &Verdict) -> bool {
    v.revision != revisions_now(p, r)
}

/// A verdict as answered: the file's, and whether it is stale.
fn verdict_json(p: &Project, r: &Review, v: &Verdict) -> Value {
    let mut out = json!(v);
    out["stale"] = json!(stale(p, r, v));
    out
}

/// `review.record.verdict`: a review's verdict, given at the revisions
/// it names now (a verdict given again replaces it).
pub fn verdict(session: &mut Session, review: &str, value: &str, summary: &str) -> Result<Value> {
    let p = session.project();
    let (rid, before) = find(p, review)?;
    let value = VerdictValue::parse(value)?;
    if summary.trim().is_empty() {
        return Err(
            Error::new(Code::InvalidParam, "a verdict says why: give --summary")
                .with("param", "summary"),
        );
    }
    let order = 1 + p
        .reviews
        .values()
        .filter_map(|l| l.item.as_ref().ok())
        .filter(|x| x.design == before.design)
        .filter_map(|x| x.verdict.as_ref())
        .map(|v| v.order)
        .max()
        .unwrap_or(0);
    let mut r = before.clone();
    r.verdict = Some(Verdict {
        value,
        summary: summary.trim().to_owned(),
        revision: revisions_now(p, before),
        order,
    });
    let what = json!(value);
    write(
        session,
        &rid,
        &r,
        &format!("verdict {}", what.as_str().unwrap_or_default()),
    )
}

/// Each design's newest verdict (ryueda 22.F): one at the current
/// revision over a stale one; between verdicts alike in that, the later
/// given (`order`); and between those given alike (on two branches,
/// merged), the later review ID.
fn newest_verdicts(p: &Project) -> BTreeMap<Id, (Id, &Review, &Verdict)> {
    let mut out: BTreeMap<Id, (Id, &Review, &Verdict)> = BTreeMap::new();
    for (id, l) in &p.reviews {
        let Ok(r) = &l.item else { continue };
        let Some(v) = &r.verdict else { continue };
        let rank = |r: &Review, v: &Verdict| (!stale(p, r, v), v.order);
        let newer = match out.get(&r.design) {
            None => true,
            Some((oid, or, ov)) => (rank(r, v), id) >= (rank(or, ov), oid),
        };
        if newer {
            out.insert(r.design.clone(), (id.clone(), r, v));
        }
    }
    out
}

/// A review.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    /// The participant who opened it.
    pub author: String,
    pub design: Id,
    /// What it looked at: `project` and `board:<id>`, each a revision.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub revisions: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub findings: BTreeMap<String, Recorded>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
}

/// Whether a review's JSON needs format 2: an adopted finding or a
/// verdict.
pub fn needs_2(v: &Value) -> bool {
    v.get("verdict").is_some()
        || v["findings"]
            .as_object()
            .is_some_and(|f| f.values().any(|x| x.get("from").is_some()))
}

/// The design review's own codes: the built-in checks' (the first nine),
/// a checklist's, and a note. A recorded finding takes these and every
/// code a check reports ([`takes`]).
pub const CODES: [Code; 11] = [
    Code::ReviewBusPullup,
    Code::ReviewResetFloating,
    Code::ReviewRegulatorCaps,
    Code::ReviewCrystalLoad,
    Code::ReviewUsbCCc,
    Code::ReviewConnectorEsd,
    Code::ReviewUnusedInput,
    Code::ReviewLedCurrent,
    Code::ReviewDividerRatio,
    Code::ReviewChecklist,
    Code::ReviewNote,
];

/// Whether a recorded finding may carry `code` (ryueda 22.F): the review's
/// own codes, and every code a check reports: ERC's and the parts' (with
/// supply), the built-in correctness rules' (`sch_*`), DRC's (every code
/// its rules give), SI's (`si_*`), PI's, and a testbench measure's. Read
/// from the checks' own lists, so a check's new code is taken with it.
pub fn takes(code: Code) -> bool {
    let name = json!(code);
    let name = name.as_str().unwrap_or_default();
    CODES.contains(&code)
        || crate::erc::CODES.iter().any(|(c, _)| *c == code)
        || crate::sourcing::SUPPLY_CODES.contains(&code)
        || crate::board::drc::RAISES.contains(&code)
        || crate::board::picmd::FINDINGS.contains(&code)
        || code == Code::SimMeasure
        || ["sch_", "si_", "review_"]
            .iter()
            .any(|p| name.starts_with(p))
}

/// What a code no review takes is told.
const TAKES: &str = "a check's code (ERC's, the built-in checks', DRC's, SI's, PI's, sim_measure), a checklist's, or review_note";

pub fn path_of(id: &Id) -> String {
    join(REVIEW, &format!("{id}.json"))
}

/// What is wrong with a review: a code no review takes.
pub fn judge(r: &Review) -> Vec<Fault> {
    r.findings
        .iter()
        .filter(|(_, f)| !takes(f.code))
        .map(|(id, f)| {
            Fault::error(
                Code::InvalidDocument,
                format!(
                    "finding {id} has code {}: a review's findings take {TAKES}",
                    json!(f.code).as_str().unwrap_or_default()
                ),
            )
            .with("pointer", format!("/findings/{id}/code"))
        })
        .collect()
}

/// Every review in `review/`, and the faults of files there that aren't
/// reviews (the `checklists` folder aside).
#[allow(clippy::type_complexity)]
pub fn load(src: &dyn Source) -> Result<(BTreeMap<Id, Loaded<Review>>, Vec<Fault>)> {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    for (file, kind) in src.list(REVIEW)? {
        let path = join(REVIEW, &file);
        if kind == Kind::Dir && file == super::checklist::CHECKLISTS_DIR {
            continue;
        }
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, "review").ok());
        let (Kind::File, Some(id)) = (kind, id) else {
            faults.push(
                Fault::warning(
                    Code::UnknownFile,
                    format!("{path} isn't a review (review/<id>.json)"),
                )
                .with("path", &path),
            );
            continue;
        };
        let Some(bytes) = src.read(&path)? else {
            continue;
        };
        let loaded = match crate::doc::read::<Review>(&bytes, &path, KIND, FORMAT) {
            Ok(r) => Loaded {
                faults: judge(&r)
                    .into_iter()
                    .map(|f| f.with("path", &path))
                    .collect(),
                item: Ok(r),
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

/// Which of `refs` no longer resolve: a block reference
/// (`<block>/<object>`, as `ryueda resolve` reads it), an occurrence of
/// design `design` as ERC's and the checklists' findings name them (a
/// component `<design>:<path>`, a pin `<design>:<path>/<pin>`, a net by
/// its flattened ID), or an object of a board as DRC's, SI's and PI's
/// findings name them ([`on_board`]), or a library component as ERC's
/// part findings name it (`lib/<alias>/libcomp/<id>`).
pub fn unresolved<'a>(p: &Project, design: &Id, refs: &'a [String]) -> Vec<&'a String> {
    let mut known: Option<std::collections::BTreeSet<String>> = None;
    refs.iter()
        .filter(|r| {
            if crate::refs::resolve(p, r).is_ok()
                || on_board(p, r)
                || crate::erc::placed_libcomp(p, r).is_some()
                || crate::refs::reads(p, r)
            {
                return false;
            }
            let set = known.get_or_insert_with(|| {
                let mut set = std::collections::BTreeSet::new();
                if let Ok(nl) = crate::netlist::flatten(p, design) {
                    for (c, o) in nl.occurrences.iter().enumerate() {
                        set.insert(o.reference.clone());
                        for i in 0..o.pins.len() {
                            set.insert(nl.pin_ref(c, i));
                        }
                    }
                    set.extend(nl.nets.iter().map(|n| n.id.clone()));
                }
                set
            });
            !set.contains(r.as_str())
        })
        .collect()
}

/// `refs` with each net named by text a board or `ryueda resolve` doesn't
/// read stored by its flattened ID (ryueda 18.B); a name two nets share
/// is `net_ambiguous`.
fn normalised(p: &Project, design: &Id, refs: &[String]) -> Result<Vec<String>> {
    let mut index: Option<crate::netref::Index> = None;
    refs.iter()
        .map(|r| {
            // A block's net, by name or ID, is kept by ID (#1757): a
            // rename leaves it naming the same net.
            if let Ok(x) = crate::refs::resolve(p, r) {
                return Ok(match x.kind {
                    crate::refs::Kind::Net => x.owner,
                    _ => (*r).clone(),
                });
            }
            if on_board(p, r) || crate::erc::placed_libcomp(p, r).is_some() {
                return Ok(r.clone());
            }
            if index.is_none() {
                index = crate::netlist::flatten(p, design)
                    .ok()
                    .map(|nl| crate::netref::Index::of(&nl));
            }
            Ok(match index.as_ref() {
                Some(x) => x.find(r)?.map_or_else(|| r.clone(), |n| n.id.clone()),
                None => r.clone(),
            })
        })
        .collect()
}

/// Whether `r` names an object a board of the project holds, as the
/// board's findings name it (ryueda 12.F's round): `<board>:outline`, a
/// part of its design by its reference designator or occurrence
/// (`<board>:C11`, placed or not, as `board_unplaced` names it) or a pad
/// of it (`<board>:C11/2`, `<board>:J2/S1@p2`), or a track, via,
/// hole, pour, keepout, drawing or channel by ID (`<board>:via/stubv`,
/// `#hole` and the like after it). Nets and layers on a board are named
/// by their block references instead.
pub fn on_board(p: &Project, r: &str) -> bool {
    let Some((b, rest)) = r.split_once(':') else {
        return false;
    };
    let Some(board) = Id::parse(b, "board").ok().and_then(|id| p.boards.get(&id)) else {
        return false;
    };
    if rest == "outline" {
        return true;
    }
    if let Some((word, id)) = rest.split_once('/') {
        let id = id.split(['/', '#']).next().unwrap_or_default();
        let has = |ids: Vec<&Id>| ids.iter().any(|k| k.as_str() == id);
        let found = match word {
            "track" => Some(has(board.tracks.keys().collect())),
            "via" => Some(has(board.vias.keys().collect())),
            "hole" => Some(has(board.holes.keys().collect())),
            "pour" => Some(has(board.pours.keys().collect())),
            "keepout" => Some(has(board.keepouts.keys().collect())),
            "drawing" => Some(has(board.drawings.keys().collect())),
            "channel" => Some(has(board.channels.keys().collect())),
            _ => None,
        };
        if let Some(found) = found {
            return found;
        }
    }
    if rest.starts_with("net:") || rest.starts_with("layer/") {
        return false;
    }
    // A part of the board's design, or a pad of it: the longest leading
    // path that names one.
    let names = crate::board::clash::occurrence_names(&[p], &board.id);
    let parts: Vec<&str> = rest
        .split('@')
        .next()
        .unwrap_or_default()
        .split('/')
        .collect();
    (1..=parts.len())
        .rev()
        .any(|n| names.contains_key(&parts[..n].join("/")))
}

fn not_found(review: &str, finding: Option<&str>) -> Error {
    let mut e = Error::new(
        Code::ReviewRecordNotFound,
        match finding {
            Some(f) => format!(
                "review {review} has no finding {f}: `ryueda review record show {review}` lists them"
            ),
            None => format!("no review {review}: `ryueda review record list` lists them"),
        },
    )
    .with("review", review);
    if let Some(f) = finding {
        e = e.with("finding", f);
    }
    e
}

fn find<'a>(p: &'a Project, review: &str) -> Result<(Id, &'a Review)> {
    let (id, l) = p
        .reviews
        .iter()
        .find(|(k, _)| k.as_str() == review)
        .ok_or_else(|| not_found(review, None))?;
    Ok((id.clone(), l.item.as_ref().map_err(Clone::clone)?))
}

fn write(session: &mut Session, id: &Id, r: &Review, what: &str) -> Result<Value> {
    let mut w = Writes::default();
    w.put(path_of(id), r, KIND);
    commit(session, &format!("review {id} {what}"), w)?;
    Ok(json!({"review": id, "path": path_of(id), "record": r,
              "revision": session.project().revision}))
}

/// `review.record.add`: a new review of a design, by `author`, noting the
/// project's revision and the board's when one is named.
pub fn add(
    session: &mut Session,
    author: &str,
    design: Option<&str>,
    board: Option<&str>,
    id: Option<&str>,
) -> Result<Value> {
    let p = session.project();
    let design = crate::netlist::one_design(p, design)?;
    let id = new_id(id, "review", |s| p.reviews.keys().any(|k| k.as_str() == s))?;
    let mut revisions = BTreeMap::from([("project".to_owned(), p.revision.clone())]);
    if let Some(b) = board {
        let b = crate::board::cmd::find(p, b)?;
        revisions.insert(format!("board:{}", b.id), b.revision.clone());
    }
    let r = Review {
        author: author.to_owned(),
        design,
        revisions,
        findings: BTreeMap::new(),
        verdict: None,
    };
    write(session, &id, &r, "opened")
}

/// What `review.record.finding` records.
pub struct New<'a> {
    /// The code; with `from`, none (the found finding's).
    pub code: Option<&'a str>,
    pub severity: Option<&'a str>,
    /// What it is about; with `from`, empty (the found finding's).
    pub refs: &'a [String],
    /// What was found; with `from`, the found finding's unless given.
    pub message: Option<&'a str>,
    pub id: Option<&'a str>,
    /// A check finding's ID to adopt (ryueda 22.F).
    pub from: Option<&'a str>,
    /// The board whose findings `from` is looked for in: the review's
    /// board, or the project's one board, unless given.
    pub board: Option<&'a str>,
}

/// The board a review reads: `given`, else the one it was opened on,
/// else the project's one board.
fn review_board(p: &Project, r: &Review, given: Option<&str>) -> Result<Option<Id>> {
    if given.is_none()
        && let Some(b) = r.revisions.keys().find_map(|k| k.strip_prefix("board:"))
        && let Ok(id) = Id::parse(b, "board")
        && p.boards.contains_key(&id)
    {
        return Ok(Some(id));
    }
    super::adopt::board_of(p, given)
}

/// What a finding adopts with `--from`: the check finding found, or
/// `invalid_param` saying where its IDs are.
fn adopted(
    session: &mut Session,
    r: &Review,
    from: &str,
    board: Option<&str>,
) -> Result<(super::adopt::Found, Option<Id>)> {
    let b = review_board(session.project(), r, board)?;
    let found = super::adopt::lookup(session, &r.design, b.as_ref(), from, false)?;
    // A board's finding (DRC, SI, PI, or a checklist's `near`) names its
    // board; ERC's and a testbench's don't depend on one.
    let b = b.filter(|_| {
        found
            .as_ref()
            .is_some_and(|f| !matches!(f.check, "erc" | "sim"))
    });
    found.map(|f| (f, b)).ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!("no check reports a finding {from} now"),
        )
        .with("param", "from")
        .with("from", from)
        .with(
            "hint",
            "a check finding's ID is in `ryueda check` or `ryueda review brief` (with --board for a board's); a testbench's after `ryueda sim run`",
        )
    })
}

/// `review.record.finding`: a finding recorded in a review, open. Its
/// references must resolve now; its ID, unless given, is ERC's form over
/// its code, design and references, so the same finding twice is refused.
pub fn finding(session: &mut Session, review: &str, n: &New) -> Result<Value> {
    let (rid, before) = find(session.project(), review).map(|(i, r)| (i, r.clone()))?;
    let mut on_board = None;
    let found = match n.from {
        Some(from) => {
            if n.code.is_some() || !n.refs.is_empty() {
                return Err(Error::new(
                    Code::InvalidParam,
                    "an adopted finding takes its code and refs from the check's: give --from without --code or --ref",
                )
                .with("param", if n.code.is_some() { "code" } else { "ref" }));
            }
            let (f, b) = adopted(session, &before, from, n.board)?;
            on_board = b;
            if let Some((id, _)) = before
                .findings
                .iter()
                .find(|(_, x)| x.from.as_ref().is_some_and(|a| a.id == f.id))
            {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("review {rid} already adopted finding {from}, as {id}"),
                )
                .with("id", id)
                .with("from", from));
            }
            Some(f)
        }
        None => None,
    };
    let p = session.project();
    let code = match &found {
        Some(f) => f.code,
        None => code_of(n.code.unwrap_or_default())?,
    };
    let severity = match (n.severity, &found) {
        (None, Some(f)) => f.severity,
        (s, _) => severity_of(s.unwrap_or("warning"))?,
    };
    let given = match &found {
        Some(f) => f.refs.clone(),
        None => n.refs.to_vec(),
    };
    let message = match (n.message, &found) {
        (Some(m), _) => m,
        (None, Some(f)) => f.message.as_str(),
        (None, None) => "",
    };
    if given.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "a finding names what it is about: give --ref",
        )
        .with("param", "ref"));
    }
    // A net named by its name is recorded by its flattened ID (ryueda
    // 18.B), so the finding keeps naming it after a rename.
    let refs = normalised(p, &before.design, &given)?;
    let refs = refs.as_slice();
    if let Some(r) = unresolved(p, &before.design, refs).first() {
        // Refused as `ryueda resolve` refuses it, with its closest names.
        crate::refs::resolve(p, r)?;
    }
    if message.trim().is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            "a finding says what it found: give --message",
        )
        .with("param", "message"));
    }
    // An adopted finding keeps its check's ID, a board's included, so
    // the record and the check name it alike (round review3).
    let fid = match (n.id, &found) {
        (Some(i), _) => Id::parse(i, "finding")?.to_string(),
        (None, Some(f)) => Id::parse(&f.id, "finding")
            .map(|i| i.to_string())
            .unwrap_or_else(|_| crate::erc::finding_id(code, &before.design, refs)),
        (None, None) => crate::erc::finding_id(code, &before.design, refs),
    };
    if before.findings.contains_key(&fid) {
        return Err(Error::new(
            Code::DuplicateId,
            format!("review {rid} already records finding {fid}"),
        )
        .with("id", &fid));
    }
    let mut r = before.clone();
    r.findings.insert(
        fid.clone(),
        Recorded {
            code,
            severity,
            refs: refs.to_vec(),
            message: message.trim().to_owned(),
            status: Status::Open,
            reason: None,
            from: found.map(|f| Adopted {
                check: f.check.to_owned(),
                id: f.id,
                board: on_board.map(|b| b.to_string()),
            }),
        },
    );
    let mut v = write(session, &rid, &r, &format!("finding {fid}"))?;
    v["finding"] = json!(fid);
    Ok(v)
}

/// A recorded finding's code, as `--code` gives it.
fn code_of(text: &str) -> Result<Code> {
    serde_json::from_value::<Code>(json!(text))
        .ok()
        .filter(|c| takes(*c))
        .ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!("{text} isn't a review finding's code: it takes {TAKES}"),
            )
            .with("param", "code")
        })
}

fn severity_of(text: &str) -> Result<Severity> {
    match text {
        "error" => Ok(Severity::Error),
        "warning" => Ok(Severity::Warning),
        other => Err(Error::new(
            Code::InvalidParam,
            format!("a finding's severity is error or warning, not {other}"),
        )
        .with("param", "severity")),
    }
}

/// What `review.record.edit` changes of a finding (ryueda 22.F).
pub struct Edit<'a> {
    pub code: Option<&'a str>,
    pub severity: Option<&'a str>,
    pub message: Option<&'a str>,
    /// Its refs replaced.
    pub refs: Option<&'a [String]>,
    pub add_refs: &'a [String],
    pub remove_refs: &'a [String],
}

/// `review.record.edit`: a recorded finding changed in place, its ID
/// kept. Its refs resolve as [`finding`]'s must; an adopted finding whose
/// code or refs change loses its `from` (the answer says `unlinked`).
pub fn edit(session: &mut Session, review: &str, finding: &str, e: &Edit) -> Result<Value> {
    let p = session.project();
    let (rid, before) = find(p, review)?;
    let Some(f) = before.findings.get(finding) else {
        return Err(not_found(review, Some(finding)));
    };
    if e.code.is_none()
        && e.severity.is_none()
        && e.message.is_none()
        && e.refs.is_none()
        && e.add_refs.is_empty()
        && e.remove_refs.is_empty()
    {
        return Err(Error::new(
            Code::InvalidParam,
            "nothing to edit: give --code, --severity, --message, --ref, --add-ref or --remove-ref",
        )
        .with("param", "finding"));
    }
    let mut g = f.clone();
    if let Some(c) = e.code {
        g.code = code_of(c)?;
    }
    if let Some(s) = e.severity {
        g.severity = severity_of(s)?;
    }
    if let Some(m) = e.message {
        if m.trim().is_empty() {
            return Err(Error::new(
                Code::InvalidParam,
                "a finding says what it found: give a --message",
            )
            .with("param", "message"));
        }
        g.message = m.trim().to_owned();
    }
    if e.refs.is_some() || !e.add_refs.is_empty() || !e.remove_refs.is_empty() {
        let mut refs: Vec<String> = match e.refs {
            Some(r) => normalised(p, &before.design, r)?,
            None => g.refs.clone(),
        };
        for r in normalised(p, &before.design, e.add_refs)? {
            if !refs.contains(&r) {
                refs.push(r);
            }
        }
        let gone = normalised(p, &before.design, e.remove_refs)?;
        for (given, r) in e.remove_refs.iter().zip(&gone) {
            if !refs.contains(r) {
                return Err(Error::new(
                    Code::InvalidParam,
                    format!("finding {finding} doesn't name {given}"),
                )
                .with("param", "remove_ref")
                .with("reference", given));
            }
        }
        refs.retain(|r| !gone.contains(r));
        if refs.is_empty() {
            return Err(Error::new(
                Code::InvalidParam,
                "a finding names what it is about: it keeps at least one ref",
            )
            .with("param", "ref"));
        }
        if let Some(r) = unresolved(p, &before.design, &refs).first() {
            crate::refs::resolve(p, r)?;
        }
        g.refs = refs;
    }
    let unlinked = g.from.is_some() && (g.code != f.code || g.refs != f.refs);
    if unlinked {
        g.from = None;
    }
    let mut r = before.clone();
    r.findings.insert(finding.to_owned(), g);
    let mut v = write(session, &rid, &r, &format!("finding {finding} edited"))?;
    v["finding"] = json!(finding);
    if unlinked {
        v["unlinked"] = json!(true);
    }
    Ok(v)
}

/// `review.record.resolve` and `review.record.waive`: a finding closed,
/// with why (a waiver must say).
pub fn close(
    session: &mut Session,
    review: &str,
    finding: &str,
    status: Status,
    reason: Option<&str>,
) -> Result<Value> {
    let (rid, before) = find(session.project(), review).map(|(i, r)| (i, r.clone()))?;
    let Some(f) = before.findings.get(finding) else {
        return Err(not_found(review, Some(finding)));
    };
    let mut reason = reason.map(str::trim).filter(|r| !r.is_empty());
    // A cleared adopted finding resolved without saying how: its check
    // stopped reporting it (ryueda 22.F).
    if status == Status::Resolved
        && reason.is_none()
        && f.status == Status::Open
        && f.from.is_some()
        && reads(session, Some(&before.design)).cleared(&rid, finding)
    {
        reason = Some("cleared");
    }
    if status == Status::Waived && reason.is_none() {
        return Err(
            Error::new(Code::InvalidParam, "a waiver says why: give --reason")
                .with("param", "reason"),
        );
    }
    let mut r = before.clone();
    r.findings.insert(
        finding.to_owned(),
        Recorded {
            status,
            reason: reason.map(str::to_owned),
            ..f.clone()
        },
    );
    let what = match status {
        Status::Resolved => "resolved",
        Status::Waived => "waived",
        Status::Open => "reopened",
    };
    write(session, &rid, &r, &format!("finding {finding} {what}"))
}

/// What an adopted finding reads now (ryueda 22.F): its check reports
/// it still, no longer (`cleared`), or the testbench it came from wasn't
/// run in this read (`sims_not_run`, which counts as before).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Reported,
    Cleared,
    SimsNotRun,
}

/// What each review's open adopted findings read now, by review and
/// finding; a finding not here (not adopted, closed, or its checks
/// couldn't say) reads as it always did. Computed once per read, from
/// the session; nothing is written.
#[derive(Clone, Debug, Default)]
pub struct Reads(pub BTreeMap<(Id, String), Read>);

impl Reads {
    pub fn get(&self, review: &Id, finding: &str) -> Option<Read> {
        self.0.get(&(review.clone(), finding.to_owned())).copied()
    }

    fn cleared(&self, review: &Id, finding: &str) -> bool {
        self.get(review, finding) == Some(Read::Cleared)
    }
}

/// [`Reads`] for every review (of `design`, or each), its checks read
/// through the session's caches: the testbenches only as far as a cache
/// holds their runs (`check --sims` and the brief run them first).
pub fn reads(session: &mut Session, design: Option<&Id>) -> Reads {
    let mut wanted: Vec<(Id, Review)> = session
        .project()
        .reviews
        .iter()
        .filter_map(|(id, l)| Some((id.clone(), l.item.as_ref().ok()?.clone())))
        .filter(|(_, r)| design.is_none_or(|d| *d == r.design))
        .filter(|(_, r)| {
            r.findings
                .values()
                .any(|f| f.status == Status::Open && f.from.is_some())
        })
        .collect();
    wanted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Reads::default();
    let mut memo: BTreeMap<(Id, Option<Id>), Option<super::adopt::Reported>> = BTreeMap::new();
    for (rid, r) in wanted {
        let Ok(own) = review_board(session.project(), &r, None) else {
            continue;
        };
        for (fid, f) in &r.findings {
            let (Status::Open, Some(from)) = (f.status, &f.from) else {
                continue;
            };
            // A board's finding is read on the board it was adopted
            // from; one whose board is gone can't say, and reads as it
            // always did.
            let board = match &from.board {
                Some(b) => match Id::parse(b, "board") {
                    Ok(b) if session.project().boards.contains_key(&b) => Some(b),
                    _ => continue,
                },
                None => own.clone(),
            };
            let key = (r.design.clone(), board);
            if !memo.contains_key(&key) {
                let got = super::adopt::reported(session, &r.design, key.1.as_ref(), false).ok();
                memo.insert(key.clone(), got);
            }
            let Some(Some(now)) = memo.get(&key) else {
                continue;
            };
            out.0.insert((rid.clone(), fid.clone()), read_of(now, from));
        }
    }
    out
}

/// What a finding adopted `from` reads against the findings reported
/// `now`: a testbench's, when the testbenches weren't all read, can't
/// say (question 2414).
fn read_of(now: &super::adopt::Reported, from: &Adopted) -> Read {
    if now.get(&from.id).is_some() {
        Read::Reported
    } else if from.check == "sim" && !now.sims_read {
        Read::SimsNotRun
    } else {
        Read::Cleared
    }
}

fn counts(r: &Review, id: &Id, reads: &Reads) -> Value {
    let n = |s: Status| r.findings.values().filter(|f| f.status == s).count();
    let mut v = json!({"open": n(Status::Open), "resolved": n(Status::Resolved), "waived": n(Status::Waived)});
    let cleared = r.findings.keys().filter(|f| reads.cleared(id, f)).count();
    if cleared > 0 {
        v["cleared"] = json!(cleared);
    }
    v
}

/// `review.record.list`: each review, its author, design and counts.
pub fn list(p: &Project, reads: &Reads) -> Value {
    let reviews: Vec<Value> = p
        .reviews
        .iter()
        .map(|(id, l)| match &l.item {
            Ok(r) => {
                let mut v = json!({"review": id, "path": path_of(id), "author": r.author,
                                   "design": r.design, "findings": counts(r, id, reads)});
                if let Some(x) = &r.verdict {
                    v["verdict"] = verdict_json(p, r, x);
                }
                v
            }
            Err(e) => json!({"review": id, "path": path_of(id), "error": e}),
        })
        .collect();
    json!({"reviews": reviews})
}

/// `review.record.show`: a review whole, each finding with whether its
/// references still resolve.
pub fn show(p: &Project, review: &str, reads: &Reads) -> Result<Value> {
    let (id, r) = find(p, review)?;
    let findings: Vec<Value> = r
        .findings
        .iter()
        .map(|(fid, f)| {
            let stale = unresolved(p, &r.design, &f.refs);
            let mut v = json!({"id": fid, "code": f.code, "severity": f.severity, "refs": f.refs,
                               "message": f.message, "status": f.status, "reason": f.reason});
            if let Some(from) = &f.from {
                v["from"] = json!(from);
            }
            // An open adopted finding: whether its check still reports it.
            match reads.get(&id, fid) {
                Some(Read::Reported) => v["cleared"] = json!(false),
                Some(Read::Cleared) => v["cleared"] = json!(true),
                Some(Read::SimsNotRun) => {
                    v["cleared"] = Value::Null;
                    v["why"] = json!("sims_not_run");
                }
                None => {}
            }
            if !stale.is_empty() {
                v["stale"] = json!(stale);
            }
            v
        })
        .collect();
    let mut out = json!({"review": id, "path": path_of(&id), "author": r.author, "design": r.design,
              "revisions": r.revisions, "findings": findings, "counts": counts(r, &id, reads)});
    if let Some(v) = &r.verdict {
        out["verdict"] = verdict_json(p, r, v);
    }
    Ok(out)
}

/// What `check` lists of recorded reviews (of `design`, or every one):
/// each open finding of severity error, as the error it is; and each open
/// finding whose references no longer resolve, as `review_stale`, a
/// warning.
pub fn check_faults(p: &Project, design: Option<&Id>, reads: &Reads) -> Vec<Fault> {
    let mut out = Vec::new();
    for (id, l) in &p.reviews {
        let Ok(r) = &l.item else { continue };
        if design.is_some_and(|d| *d != r.design) {
            continue;
        }
        for (fid, f) in &r.findings {
            // A finding whose check no longer reports it isn't counted
            // (ryueda 22.F): it reads cleared until it is resolved.
            if f.status != Status::Open || reads.cleared(id, fid) {
                continue;
            }
            let stale = unresolved(p, &r.design, &f.refs);
            if !stale.is_empty() {
                out.push(
                    Fault::warning(
                        Code::ReviewStale,
                        format!(
                            "review {id}'s finding {fid} names what no longer exists: {}",
                            stale
                                .iter()
                                .map(|s| s.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    )
                    .with("review", id.as_str())
                    .with("finding", fid)
                    .with("refs", json!(stale)),
                );
            }
            if f.severity == Severity::Error {
                out.push(Fault {
                    severity: Severity::Error,
                    error: Error::new(f.code, format!("review {id}: {}", f.message))
                        .with("review", id.as_str())
                        .with("finding", fid)
                        .with("refs", json!(f.refs)),
                });
            }
        }
    }
    // The design's newest verdict, when it says not ready (22.F): an
    // error until a new verdict is given.
    for (d, (id, r, v)) in newest_verdicts(p) {
        if v.value != VerdictValue::NotReady || design.is_some_and(|x| *x != d) {
            continue;
        }
        let stale = stale(p, r, v);
        out.push(
            Fault::error(
                Code::ReviewNotReady,
                format!(
                    "review {id} says design {d} isn't ready{}: {}; when it is, record a new verdict with `ryueda review record verdict {id} ready --summary <why>`",
                    if stale { " (at an earlier revision)" } else { "" },
                    v.summary
                ),
            )
            .with("review", id.as_str())
            .with("summary", &v.summary)
            .with("stale", stale),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_takes_checklist_codes_and_notes_only() {
        let r: Review = serde_json::from_str(
            r#"{"author": "agent", "design": "d", "findings": {
                "f1": {"code": "review_note", "severity": "warning", "refs": ["b/r1"],
                       "message": "m", "status": "open"},
                "f2": {"code": "invalid_param", "severity": "error", "refs": ["b/r1"],
                       "message": "m", "status": "waived", "reason": "r"}}}"#,
        )
        .unwrap();
        let f = judge(&r);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].error.details["pointer"], "/findings/f2/code");
        // A status no finding has doesn't read.
        assert!(
            serde_json::from_str::<Recorded>(
                r#"{"code": "review_note", "severity": "warning", "refs": [], "message": "m", "status": "maybe"}"#
            )
            .is_err()
        );
        assert_eq!(CODES.len(), 11);
        assert_eq!(CODES[10], Code::ReviewNote);
    }

    #[test]
    fn a_sim_finding_reads_sims_not_run_until_its_benches_are_read() {
        use super::super::adopt::{Found, Reported};
        let sim = Adopted {
            check: "sim".into(),
            id: "sim:i2c:rise".into(),
            board: None,
        };
        let erc = Adopted {
            check: "erc".into(),
            id: "0123456789abcdef".into(),
            board: None,
        };
        let unread = Reported {
            found: Vec::new(),
            sims_read: false,
        };
        assert_eq!(read_of(&unread, &sim), Read::SimsNotRun);
        assert_eq!(read_of(&unread, &erc), Read::Cleared);
        let read = Reported {
            found: Vec::new(),
            sims_read: true,
        };
        assert_eq!(read_of(&read, &sim), Read::Cleared);
        let still = Reported {
            found: vec![Found {
                check: "sim",
                id: "sim:i2c:rise".into(),
                code: Code::SimMeasure,
                severity: Severity::Error,
                refs: Vec::new(),
                message: String::new(),
            }],
            sims_read: false,
        };
        assert_eq!(read_of(&still, &sim), Read::Reported);
        // Not cleared, it counts as before.
        let mut reads = Reads::default();
        let rid = Id::parse("r1", "review").unwrap();
        reads.0.insert((rid.clone(), "f".into()), Read::SimsNotRun);
        assert!(!reads.cleared(&rid, "f"));
    }

    #[test]
    fn check_codes_are_taken_and_others_refused() {
        for c in [
            Code::NetShort,
            Code::PartUnidentified,
            Code::PinUnconnected,
            Code::PiDecouplingFar,
            Code::DrcClearance,
            Code::SiImpedance,
            Code::SchDecouplingMissing,
            Code::SimMeasure,
            Code::ReviewNote,
            Code::ReviewBusPullup,
        ] {
            assert!(takes(c), "{c:?}");
        }
        for c in [Code::InvalidParam, Code::CheckFailed, Code::Usage] {
            assert!(!takes(c), "{c:?}");
        }
    }

    fn review() -> Review {
        serde_json::from_str(
            r#"{"author": "agent", "design": "d", "revisions": {"project": "r1"}, "findings": {
                "f1": {"code": "review_note", "severity": "warning", "refs": ["b/r1"],
                       "message": "m", "status": "open"}}}"#,
        )
        .unwrap()
    }

    fn bytes(r: &Review) -> String {
        let mut w = Writes::default();
        w.put(path_of(&Id::parse("x", "review").unwrap()), r, KIND);
        let (_, text) = w.0.pop().unwrap();
        text.unwrap()
    }

    #[test]
    fn a_review_without_from_or_verdict_keeps_format_1_bytes() {
        let text = bytes(&review());
        assert!(text.contains("\"format\": 1"), "{text}");
        assert!(
            !text.contains("from") && !text.contains("verdict"),
            "{text}"
        );
        let back: Review =
            crate::doc::read(text.as_bytes(), "review/x.json", KIND, FORMAT).unwrap();
        assert_eq!(back, review());
    }

    #[test]
    fn from_or_verdict_writes_format_2_and_reads_back() {
        let mut adopted = review();
        adopted.findings.get_mut("f1").unwrap().from = Some(Adopted {
            check: "erc".into(),
            id: "0123456789abcdef".into(),
            board: None,
        });
        let mut judged = review();
        judged.verdict = Some(Verdict {
            value: VerdictValue::NotReady,
            summary: "not ready to order".into(),
            revision: BTreeMap::from([("project".into(), "r1".into())]),
            order: 1,
        });
        for r in [adopted, judged] {
            let text = bytes(&r);
            assert!(text.contains("\"format\": 2"), "{text}");
            let back: Review =
                crate::doc::read(text.as_bytes(), "review/x.json", KIND, FORMAT).unwrap();
            assert_eq!(back, r);
            // A build that reads only format 1 refuses it rather than
            // dropping what it can't read.
            assert_eq!(
                crate::doc::read::<Review>(text.as_bytes(), "review/x.json", KIND, 1)
                    .unwrap_err()
                    .code,
                Code::FormatTooNew
            );
        }
    }
}
