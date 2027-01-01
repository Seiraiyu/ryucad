//! The DRC findings an import's source carried (ryueda 22.C, #1552):
//! recorded at import and update, judged on the boards as the import
//! planned them (never the project's, so the user's own findings are
//! never the source's), and marked on every list of findings after.

use super::areas::Filled;
use super::record::{Carried, Options};
use super::rounded::Rounded;
use crate::board::rules::RulesFile;
use crate::board::shapes::BoardShapes;
use crate::error::{Code, Result};
use crate::id::Id;
use std::collections::BTreeMap;
use std::sync::Arc;

/// What [`via_in_pad`] built of each planned board it judged, for
/// [`of_planned`]'s check (ryueda 23.C). A board's shapes read its rules'
/// clearances and openings, never its waivers, so the waivers written
/// between the two leave them as they were; building them once saved
/// limesdr-usb's import its second pour fill (51 s on cox-worker-1).
pub type Built = BTreeMap<Id, Prepared>;

/// One planned board as [`via_in_pad`] left it.
pub enum Prepared {
    /// The session's kept check carried to the planned view (ryueda 23.E):
    /// carried again, [`of_planned`] judges only what the waivers moved.
    Fork(Box<crate::board::live::Live>),
    /// Shapes built whole, for a board the project doesn't have yet.
    Shapes(Arc<BoardShapes>),
    /// What the plan last built of such a board, for its next build to
    /// start from (#2348).
    Filled(Box<Filled>),
}

impl Prepared {
    fn filled(self) -> Option<Filled> {
        match self {
            Prepared::Filled(f) => Some(*f),
            _ => None,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread judged an import's planned boards
    /// (ryueda 23.E's test of #1686).
    pub(crate) static JUDGED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Each part's footprint, by its reference in findings (`<board>:R1`).
pub type Footprints = BTreeMap<String, String>;

/// The source's findings, the footprints of the parts they name, and the
/// gaps that are only the import's rounding (#2501), which aren't among
/// them.
pub type Judged = (Vec<Carried>, Footprints, Vec<Rounded>);

/// What a record holds of `judged`: no footprints where its findings name
/// no part, so its format stays 3.
pub fn recorded(
    judged: Option<Judged>,
) -> (Option<Vec<Carried>>, Option<Footprints>, Vec<Rounded>) {
    match judged {
        Some((f, parts, rounded)) => (Some(f), Some(parts).filter(|p| !p.is_empty()), rounded),
        None => (None, None, Vec::new()),
    }
}

/// The parts of board `b` as `p` has it, each with its footprint.
pub fn footprints(p: &crate::project::Project, b: &crate::board::load::BoardFiles) -> Footprints {
    let Ok(f) = &b.board.item else {
        return Footprints::new();
    };
    let Ok((_, occs)) = crate::board::occ::occurrences(p, &f.design) else {
        return Footprints::new();
    };
    occs.iter()
        .filter_map(|o| Some((format!("{}:{}", b.id, o.label()), o.footprint_ref.clone()?)))
        .collect()
}

/// What a finding's code judges of a part besides its footprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Judges {
    /// Its placement alone: whether it has one, its side, its turn.
    Placement,
    /// Its designator's height, and a stroke the footprint gives.
    Size,
    /// Its designator's turn.
    Turn,
}

/// The codes that judge of a part only what its placement holds, so a
/// finding of one stays the source's when the footprint is swapped
/// (#1918): of every code in [`crate::board::drc::RAISES`] a finding on a
/// part can carry, the rest judge its pads, copper, openings, courtyard or
/// art, or may (`silk_overlap` doesn't say whether the silk is the
/// designator's). A size or turn the placement leaves out is the
/// footprint's, so it is read there first ([`PartNow`]).
pub(crate) const PLACEMENTS: &[(Code, Judges)] = &[
    (Code::BoardUnplaced, Judges::Placement),
    (Code::PlacementSide, Judges::Placement),
    (Code::PlacementOrientation, Judges::Placement),
    (Code::SilkTextSmall, Judges::Size),
    (Code::DesignatorUnreadable, Judges::Turn),
];

/// A part as its board has it now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartNow {
    pub footprint: String,
    /// Whether its placement gives its designator's size, and its turn.
    pub size: bool,
    pub turn: bool,
}

/// Each part of a board now, by its reference in findings.
pub type PartsNow = BTreeMap<String, PartNow>;

/// The parts of board `b` as `p` has it.
pub fn parts_now(p: &crate::project::Project, b: &crate::board::load::BoardFiles) -> PartsNow {
    let Ok(f) = &b.board.item else {
        return PartsNow::new();
    };
    let Ok((_, occs)) = crate::board::occ::occurrences(p, &f.design) else {
        return PartsNow::new();
    };
    occs.iter()
        .filter_map(|o| {
            let place = b.placements.get(&o.reference);
            let field = place
                .and_then(|l| l.item.as_ref().ok())
                .and_then(|pl| pl.fields.reference.as_ref());
            let now = PartNow {
                footprint: o.footprint_ref.clone()?,
                size: field.is_some_and(|f| f.size_nm.is_some()),
                turn: field.is_some_and(|f| f.rotation_mdeg.is_some()),
            };
            Some((format!("{}:{}", b.id, o.label()), now))
        })
        .collect()
}

/// Whether `f`, on a part as it is `now`, judges only what the part's
/// placement holds ([`PLACEMENTS`]).
fn of_placement(f: &crate::board::drc::Finding, now: &PartNow) -> bool {
    let Some((_, judges)) = PLACEMENTS.iter().find(|(c, _)| *c == f.code) else {
        return false;
    };
    let nm = |k: &str| f.details[k].as_i64();
    match judges {
        Judges::Placement => true,
        // The height alone at fault: the stroke is the footprint's.
        Judges::Size => {
            let thin = nm("stroke_nm")
                .zip(nm("stroke_min_nm"))
                .is_some_and(|(is, min)| is < min);
            now.size && !thin
        }
        Judges::Turn => now.turn,
    }
}

/// The part in `parts` a finding's reference names, itself or one of its
/// pads or graphics (`b:R1`, `b:R1/2`, `b:R1#graphic/3`), with its
/// footprint. The longest name wins: an occurrence's may hold a `/`.
fn part_of<'a>(r: &str, parts: &'a Footprints) -> Option<(&'a String, &'a String)> {
    let mut end = r.len();
    loop {
        if let Some(found) = parts.get_key_value(&r[..end]) {
            return Some(found);
        }
        end = r[..end].rfind(['/', '#'])?;
    }
}

/// The entries of `parts` that `findings` name.
fn named(findings: &[Carried], parts: &Footprints) -> Footprints {
    findings
        .iter()
        .flat_map(|c| &c.refs)
        .filter_map(|r| part_of(r, parts))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The IDs of the findings that name a part whose footprint is another now
/// than the one the source's board placed (#1918): not the source's any
/// longer, though an ID, made of a finding's code and references, says
/// they are the same. One of `list`, the board's findings now, that judges
/// only what the part's placement holds stays the source's.
pub fn swapped(
    carried: &[Carried],
    was: Option<&Footprints>,
    now: &PartsNow,
    list: &[crate::board::drc::Finding],
) -> std::collections::BTreeSet<String> {
    let Some(was) = was else {
        return Default::default();
    };
    let placed: BTreeMap<&str, &crate::board::drc::Finding> = list
        .iter()
        .filter(|f| PLACEMENTS.iter().any(|(c, _)| *c == f.code))
        .map(|f| (f.id.as_str(), f))
        .collect();
    carried
        .iter()
        .filter(|c| {
            c.refs
                .iter()
                .filter_map(|r| part_of(r, was))
                .filter_map(|(part, f)| Some((f, now.get(part)?)))
                .any(|(f, n)| {
                    n.footprint != *f
                        && !placed
                            .get(c.id.as_str())
                            .is_some_and(|x| of_placement(x, n))
                })
        })
        .map(|c| c.id.clone())
        .collect()
}

/// A record's own `findings`, kept because the source planned what it had
/// (ryueda 23.E), with their parts' footprints: read from the plan for a
/// record from before it held them.
pub fn kept(
    session: &crate::session::Session,
    findings: &[Carried],
    footprints_then: Option<&Footprints>,
    rounded: &[Rounded],
    planned: &super::write::Planned,
) -> Result<Judged> {
    let parts = match footprints_then {
        Some(f) => f.clone(),
        // Copper, holes and pours alone: no part to look up.
        None if findings.iter().all(|c| c.refs.iter().all(|r| is_copper(r))) => Footprints::new(),
        None => {
            let view = source_view(session, &planned.writes, &planned.blobs)?;
            let all: Footprints = view
                .boards
                .values()
                .flat_map(|b| footprints(&view, b))
                .collect();
            named(findings, &all)
        }
    };
    Ok((findings.to_vec(), parts, rounded.to_vec()))
}

/// Whether a finding's reference is a track's, via's, hole's, pour's or
/// drawing's, by [`crate::board::layout::Built::reference`]'s forms.
fn is_copper(r: &str) -> bool {
    r.split_once(':').is_some_and(|(_, r)| {
        ["track/", "via/", "hole/", "pour/", "drawing/"]
            .iter()
            .any(|k| r.starts_with(k))
    })
}

/// The project with each board and block `planned` writes as the plan
/// alone has it (#2334): the files the project holds in their folders that
/// the plan doesn't write (a track, via, pour, drawing, part or net the
/// user added) are left out. [`crate::write::proposed_with`] alone keeps
/// them, and a short the user drew was then the source's.
pub fn source_view(
    session: &crate::session::Session,
    writes: &crate::write::Writes,
    blobs: &[(String, Arc<[u8]>)],
) -> Result<crate::project::Project> {
    let mut writes = writes.clone();
    let planned: std::collections::BTreeSet<&str> = writes
        .0
        .iter()
        .filter(|(_, t)| t.is_some())
        .map(|(p, _)| p.as_str())
        .collect();
    let folders: std::collections::BTreeSet<&str> =
        planned.iter().filter_map(|p| owned_folder(p)).collect();
    let held = session.files();
    let theirs: std::collections::BTreeSet<String> = held
        .keys()
        .chain(session.dry_writes().iter().map(|(p, _)| p))
        .filter(|p| {
            !planned.contains(p.as_str()) && owned_folder(p).is_some_and(|f| folders.contains(f))
        })
        .cloned()
        .collect();
    for p in theirs {
        writes.delete(p);
    }
    crate::write::proposed_with(session, &writes, blobs)
}

/// Who [`via_in_pad`]'s waivers are by, and how their reasons start.
const WAIVED_BY: &str = "ryueda import";
const WAIVED_FOR: &str = "imported from ";

/// Waivers of findings another ryueda took for the source's, as the update
/// leaves them (#2334).
#[derive(Debug, Default, PartialEq)]
pub struct NotSources {
    /// Still there once the update is written, for the user to keep or
    /// delete, since nothing tells which they meant.
    pub kept: Vec<serde_json::Value>,
    /// The import's own, which the update drops: their findings show again.
    pub dropped: Vec<serde_json::Value>,
}

/// The waivers of `planned`'s boards that aren't for the source's findings
/// (#2334), where `writes` is what the update of import `id` writes: those
/// written with `--from-import` for findings record `was` held as the
/// source's and `now` doesn't, and the import's own vias in pads (up to
/// 0.4.0 the user's too) that `planned` doesn't waive.
pub fn waived_not_sources(
    p: &crate::project::Project,
    id: &Id,
    (was, now): (&super::record::Record, &super::record::Record),
    planned: &super::write::Planned,
    writes: &crate::write::Writes,
) -> Result<NotSources> {
    let held = |r: &super::record::Record| -> std::collections::BTreeSet<String> {
        let all = r.findings.iter().flatten();
        all.map(|c| c.id.clone()).collect()
    };
    let (was, now) = (held(was), held(now));
    let from = format!("({})", super::record::path_of(id));
    let mut out = NotSources::default();
    for b in p.boards.values() {
        let Some(Ok(rules)) = b.rules.as_ref().map(|r| r.item.as_ref()) else {
            continue;
        };
        // Another import's board, or the user's: not this update's to say.
        let dir = format!("{}/", crate::board::file::board_dir(&b.id));
        let ours = |(p, t): &(String, Option<String>)| t.is_some() && p.starts_with(&dir);
        if !planned.writes.0.iter().any(ours) {
            continue;
        }
        // A source with no rules and no waivers plans no rules file, and
        // the update deletes one nobody edited.
        let theirs = planned_rules(planned, &b.id)?.unwrap_or_default();
        let after = match last_of(writes, &rules_path(&b.id)) {
            Some(Some(text)) => read_rules(&b.id, text)?,
            Some(None) => RulesFile::default(),
            None => rules.clone(),
        };
        for (f, w) in &rules.waivers {
            let own = w.by == WAIVED_BY || w.reason.starts_with(WAIVED_FOR);
            let not_sources = if own {
                !theirs.waivers.contains_key(f)
            } else {
                was.contains(f) && !now.contains(f) && w.reason.ends_with(&from)
            };
            if !not_sources {
                continue;
            }
            let list = if after.waivers.contains_key(f) {
                &mut out.kept
            } else {
                &mut out.dropped
            };
            list.push(serde_json::json!({
                "board": b.id, "finding": f, "code": w.code, "refs": w.refs,
            }));
        }
    }
    Ok(out)
}

/// The board's or block's folder a path lies in: `boards/<id>` or
/// `blocks/<id>`.
fn owned_folder(path: &str) -> Option<&str> {
    let (kind, rest) = path.split_once('/')?;
    if !matches!(kind, "boards" | "blocks") {
        return None;
    }
    let (id, _) = rest.split_once('/')?;
    path.get(..kind.len() + 1 + id.len())
}

/// The findings of every board `planned` holds for import `name`, as the
/// import writes them, sorted by ID, with the footprints of the parts they
/// name; `None` for an import with no board.
pub fn of_planned(
    session: &mut crate::session::Session,
    name: &Id,
    m: &super::model::Import,
    opts: &Options,
    planned: &super::write::Planned,
    mut built: Built,
) -> Result<Option<Judged>> {
    if m.boards.is_empty() {
        return Ok(None);
    }
    #[cfg(test)]
    JUDGED.with(|c| c.set(c.get() + 1));
    let mut view = None;
    let mut out = Vec::new();
    let mut rounded = Vec::new();
    let mut parts = Footprints::new();
    let mut place = |bid: &Id, rules: &crate::board::rules::Rules| {
        // Each part as `Occ::label` names it.
        for (occ, f) in &rules.parts {
            if let Some(fp) = &f.footprint {
                let label = f.refdes.as_ref().unwrap_or(occ);
                parts.insert(format!("{bid}:{label}"), fp.clone());
            }
        }
    };
    for (n, (k, mb)) in m.boards.iter().enumerate() {
        let bid = super::write::board_id(name, k, n, opts)?;
        let mut round = |c: &crate::board::drc::BoardCheck| {
            rounded.extend(super::rounded::of_board(name, &bid, mb, c));
        };
        // A fork differs from the plan only in its waivers, which no rule
        // reads (ryueda 23.E): its raw findings under the planned rules
        // file are the plan's, without the view or a second carry.
        if let Some(Prepared::Fork(live)) = built.get(&bid)
            && let Some(rules) = planned_rules(planned, &bid)?
        {
            place(&bid, &live.check().rules);
            round(live.check());
            out.extend(carried_of(&crate::board::drc::findings_with(
                live.check(),
                &rules,
                bid.as_str(),
            )));
            continue;
        }
        if view.is_none() {
            view = Some(source_view(session, &planned.writes, &planned.blobs)?);
        }
        let view = view.as_ref().expect("built above");
        let Some(b) = view.boards.get(&bid) else {
            continue;
        };
        match planned_check(session, view, b, built.remove(&bid))? {
            Planned::Carried(live) => {
                place(&bid, &live.check().rules);
                round(live.check());
                out.extend(carried_of(&live.check().findings));
            }
            Planned::Whole(check) => {
                place(&bid, &check.rules);
                round(&check);
                out.extend(carried_of(&check.findings));
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    rounded.sort_by(|a, b| a.id.cmp(&b.id));
    // The source has none of these: only the import does.
    out.retain(|c| rounded.binary_search_by(|r| r.id.cmp(&c.id)).is_err());
    let parts = named(&out, &parts);
    Ok(Some((out, parts, rounded)))
}

/// Board `bid`'s rules file as `planned` writes it; `None` where the plan
/// writes none.
fn planned_rules(planned: &super::write::Planned, bid: &Id) -> Result<Option<RulesFile>> {
    match last_of(&planned.writes, &rules_path(bid)) {
        Some(Some(text)) => read_rules(bid, text).map(Some),
        _ => Ok(None),
    }
}

/// Board `bid`'s rules file's path.
fn rules_path(bid: &Id) -> String {
    crate::source::join(
        &crate::board::file::board_dir(bid),
        crate::board::RULES_FILE,
    )
}

/// What `writes` leaves at `path`: its text, or `None` for a deletion;
/// nothing where it doesn't write there.
fn last_of<'a>(writes: &'a crate::write::Writes, path: &str) -> Option<Option<&'a str>> {
    let (_, text) = writes.0.iter().rev().find(|(p, _)| p == path)?;
    Some(text.as_deref())
}

/// Board `bid`'s rules file read from `text`.
fn read_rules(bid: &Id, text: &str) -> Result<RulesFile> {
    crate::doc::read(
        text.as_bytes(),
        &rules_path(bid),
        crate::board::RULES_KIND,
        crate::board::rules::FORMAT,
    )
}

/// The planned view with board `bid`'s planned rules given the waivers
/// the project's rules file holds now; `None` when they hold the same
/// already, or there is no planned or kept rules file to match.
fn with_kept_waivers(
    session: &crate::session::Session,
    planned: &super::write::Planned,
    bid: &Id,
) -> Result<Option<crate::project::Project>> {
    let path = crate::source::join(
        &crate::board::file::board_dir(bid),
        crate::board::RULES_FILE,
    );
    let Some(mut rules) = planned_rules(planned, bid)? else {
        return Ok(None);
    };
    let Some(kept) = session
        .project()
        .boards
        .get(bid)
        .and_then(|b| b.rules.as_ref())
        .and_then(|r| r.item.as_ref().ok())
    else {
        return Ok(None);
    };
    if rules.waivers == kept.waivers {
        return Ok(None);
    }
    rules.waivers = kept.waivers.clone();
    let mut writes = planned.writes.clone();
    writes.0.retain(|(p, _)| *p != path);
    writes.put(path, &rules, crate::board::RULES_KIND);
    Ok(Some(source_view(session, &writes, &planned.blobs)?))
}

/// What a record keeps of `findings`: every one but `waiver_unused`, in
/// their order.
pub(crate) fn carried_of(findings: &[crate::board::drc::Finding]) -> Vec<Carried> {
    findings
        .iter()
        .filter(|f| f.code != Code::WaiverUnused)
        .map(|f| Carried {
            measured: crate::board::rules::measurement(f.code, &f.details).map(|(v, _)| v),
            id: f.id.clone(),
            code: f.code,
            refs: f.refs.clone(),
        })
        .collect()
}

/// A planned board's check, and how it was made.
enum Planned {
    /// The session's kept check of the board, forked and carried to the
    /// planned view (ryueda 23.E, #1769): it judges again only what the
    /// plan changed.
    Carried(Box<crate::board::live::Live>),
    /// A check from nothing: a board the project doesn't have yet, or one
    /// it can't check now.
    Whole(Box<crate::board::drc::BoardCheck>),
}

/// Board `b` as `view` plans it, checked: carried from the session's kept
/// check where the project has the board and it checks, else whole (over
/// `shapes` when built already). The same findings either way.
fn planned_check(
    session: &mut crate::session::Session,
    view: &crate::project::Project,
    b: &crate::board::load::BoardFiles,
    prepared: Option<Prepared>,
) -> Result<Planned> {
    let mut filled = None;
    let shapes = match prepared {
        Some(Prepared::Fork(mut live)) => {
            live.update(view, b)?;
            return Ok(Planned::Carried(live));
        }
        Some(Prepared::Shapes(s)) => Some(s),
        Some(Prepared::Filled(f)) => {
            filled = Some(f);
            None
        }
        None => None,
    };
    if let Some(live) = fork_to(session, view, b)? {
        return Ok(Planned::Carried(Box::new(live)));
    }
    Ok(Planned::Whole(Box::new(match shapes {
        Some(s) => crate::board::drc::check_shapes(view, b, s)?,
        None => {
            let s = Filled::build(view, b, filled.as_deref())?;
            drop(filled);
            crate::board::drc::check_shapes(view, b, Arc::new(s))?
        }
    })))
}

/// The session's kept check of board `b`, forked and carried to `view`;
/// `None` for a board the project doesn't have, or one it can't check now.
fn fork_to(
    session: &mut crate::session::Session,
    view: &crate::project::Project,
    b: &crate::board::load::BoardFiles,
) -> Result<Option<crate::board::live::Live>> {
    if !session.project().boards.contains_key(&b.id) {
        return Ok(None);
    }
    let Ok(mut live) = session.board_fork(&b.id) else {
        return Ok(None);
    };
    live.update(view, b)?;
    Ok(Some(live))
}

/// Each board's via-in-pad note, and its source's unjudged vias waived
/// (ryueda 23.C, #1709 part 2; Q2109, answered by the coxswain under the
/// owner's take-the-recommended-option rule). A board whose rule came
/// from its source is noted with the rule. One whose source's DRC never
/// judged vias in pads (`ViaInPadFrom::Unchecked`) gets a waiver for
/// every `drc_via_in_pad` its planned board finds, written into the
/// planned rules file with the reason `imported from <source>: <why>`,
/// so a via added after import is judged. Runs before the import hashes
/// what it writes.
pub fn via_in_pad(
    session: &mut crate::session::Session,
    name: &Id,
    m: &super::model::Import,
    opts: &Options,
    planned: &mut super::write::Planned,
) -> Result<Built> {
    use super::model::{Note, ViaInPadFrom};
    use crate::board::rules::Waiver;
    let mut todo = Vec::new();
    for (n, (k, b)) in m.boards.iter().enumerate() {
        let bid = super::write::board_id(name, k, n, opts)?;
        match &b.via_in_pad_from {
            Some(ViaInPadFrom::Rule { source, said }) => {
                planned.notes.push(
                    Note::warning(
                        Code::ImportViaInPad,
                        source,
                        "via_in_pad",
                        &format!("the source's via-in-pad rule carried, from {said}"),
                    )
                    .with("board", bid.as_str())
                    .with("rule", b.rules.via_in_pad)
                    .with("from", said),
                );
            }
            Some(ViaInPadFrom::Unchecked { source, why }) => {
                todo.push((bid, source.clone(), why.clone()));
            }
            None => {}
        }
    }
    // A board the project has is judged by its kept check, carried.
    let held = &session.project().boards;
    let mut built: Built = std::mem::take(&mut planned.filled)
        .into_iter()
        .filter(|(b, _)| !held.contains_key(b))
        .map(|(b, f)| (b, Prepared::Filled(Box::new(f))))
        .collect();
    if todo.is_empty() {
        return Ok(built);
    }
    // The plan as it stands, built only where a board needs it: the fork
    // is carried to the plan with the kept waivers, a view of its own.
    let mut view: Option<crate::project::Project> = None;
    for (bid, source, why) in todo {
        // That rule alone: the whole check doubled a large board's import.
        // Its shapes are the kept check's, carried, where the project has
        // the board (ryueda 23.E): building them whole was most of an
        // update's via-in-pad step.
        // The planned rules hold no waivers yet, and a rules file that
        // differs rebuilds a kept check whole: the fork is carried to the
        // plan with the waivers the project holds, which no shape reads.
        let waived =
            with_kept_waivers(session, planned, &bid)?.filter(|v| v.boards.contains_key(&bid));
        if waived.is_none() && view.is_none() {
            view = Some(source_view(session, &planned.writes, &planned.blobs)?);
        }
        let sv = match &waived {
            Some(v) => v,
            None => view.as_ref().expect("built above"),
        };
        let Some(sb) = sv.boards.get(&bid) else {
            continue;
        };
        let forking = crate::profile::stage("import.via_in_pad.fork");
        let forked = fork_to(session, sv, sb)?;
        drop(forking);
        let _judging = crate::profile::stage("import.via_in_pad.rule");
        let (prepared, found) = match forked {
            // The fork's connectivity and rules, the plan's waivers.
            Some(live) => {
                let rules = match planned_rules(planned, &bid)? {
                    Some(r) => r,
                    None => sb
                        .rules
                        .as_ref()
                        .and_then(|r| r.item.as_ref().ok())
                        .cloned()
                        .unwrap_or_default(),
                };
                let found = crate::board::drc::via_in_pad_in(live.check(), &rules, bid.as_str());
                (Prepared::Fork(Box::new(live)), found)
            }
            None => {
                if view.is_none() {
                    view = Some(source_view(session, &planned.writes, &planned.blobs)?);
                }
                let view = view.as_ref().expect("built above");
                let Some(b) = view.boards.get(&bid) else {
                    continue;
                };
                let was = built.remove(&bid).and_then(Prepared::filled);
                let s = Filled::build(view, b, was.as_ref())?;
                drop(was);
                let s = Arc::new(s);
                let found = crate::board::drc::via_in_pad_of(view, b, &s)?;
                (Prepared::Shapes(s), found)
            }
        };
        let found: Vec<crate::board::drc::Finding> =
            found.into_iter().filter(|f| f.waived.is_none()).collect();
        built.insert(bid.clone(), prepared);
        if !found.is_empty() {
            let path = crate::source::join(
                &crate::board::file::board_dir(&bid),
                crate::board::RULES_FILE,
            );
            let mut rules: RulesFile = match planned.writes.0.iter().rev().find(|(p, _)| *p == path)
            {
                Some((_, Some(t))) => crate::doc::read(
                    t.as_bytes(),
                    &path,
                    crate::board::RULES_KIND,
                    crate::board::rules::FORMAT,
                )?,
                _ => RulesFile::default(),
            };
            let reason = format!("{WAIVED_FOR}{source}: {why}");
            for f in &found {
                rules.waivers.insert(
                    f.id.clone(),
                    Waiver {
                        code: f.code,
                        refs: f.refs.clone(),
                        reason: reason.clone(),
                        by: WAIVED_BY.to_owned(),
                        limit: None,
                    },
                );
            }
            planned.writes.0.retain(|(p, _)| *p != path);
            planned.writes.put(path, &rules, crate::board::RULES_KIND);
        }
        planned.notes.push(
            Note::warning(
                Code::ImportViaInPad,
                &source,
                "via_in_pad",
                &format!(
                    "{why}: {} vias already in pads waived; a via added later is judged",
                    found.len()
                ),
            )
            .with("board", bid.as_str())
            .with("why", &why)
            .with("waived", found.len()),
        );
    }
    Ok(built)
}

/// What marking one import's findings found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Tally {
    /// Carried and still there, no worse.
    pub count: usize,
    /// Carried and gone.
    pub cleared: usize,
    /// Carried and worse.
    pub worse: usize,
}

/// Marks `list` by one record's findings: `from_source: true` where the
/// record holds a finding's ID and it is no worse than recorded,
/// `from_source: false` with `was` where it got worse. The [`swapped`]
/// ones aren't marked, and count as cleared.
pub fn mark_with(
    carried: &[Carried],
    swapped: &std::collections::BTreeSet<String>,
    list: &mut [crate::board::drc::Finding],
) -> Tally {
    let by_id: std::collections::BTreeMap<&str, &Carried> = carried
        .iter()
        .filter(|c| !swapped.contains(&c.id))
        .map(|c| (c.id.as_str(), c))
        .collect();
    let mut t = Tally::default();
    let mut seen = std::collections::BTreeSet::new();
    for f in list.iter_mut() {
        let Some(c) = by_id.get(f.id.as_str()) else {
            continue;
        };
        seen.insert(f.id.clone());
        let worse = match (
            c.measured,
            crate::board::rules::measurement(f.code, &f.details),
        ) {
            (Some(was), Some((now, larger_worse))) => {
                if larger_worse {
                    now > was
                } else {
                    now < was
                }
            }
            _ => false,
        };
        if worse {
            f.from_source = Some(false);
            f.was = c.measured;
            t.worse += 1;
        } else {
            f.from_source = Some(true);
            t.count += 1;
        }
    }
    t.cleared = carried.iter().filter(|c| !seen.contains(&c.id)).count();
    t
}

/// Marks board `board`'s findings by every import whose record holds
/// findings of that board, each import's tally by name.
pub fn mark(
    p: &crate::project::Project,
    board: &Id,
    list: &mut [crate::board::drc::Finding],
) -> std::collections::BTreeMap<String, Tally> {
    let mut out = std::collections::BTreeMap::new();
    let mut now: Option<PartsNow> = None;
    for (name, l) in &p.imports {
        let Ok(r) = &l.item else {
            continue;
        };
        let Some(all) = &r.findings else {
            continue;
        };
        let mine: Vec<Carried> = all
            .iter()
            .filter(|c| crate::board::drc::is_finding_id(&c.id, c.code, board.as_str(), &c.refs))
            .cloned()
            .collect();
        if mine.is_empty() {
            continue;
        }
        let swapped = match &r.footprints {
            Some(_) => {
                let now = now.get_or_insert_with(|| {
                    p.boards
                        .get(board)
                        .map(|b| parts_now(p, b))
                        .unwrap_or_default()
                });
                swapped(&mine, r.footprints.as_ref(), now, list)
            }
            None => Default::default(),
        };
        out.insert(name.to_string(), mark_with(&mine, &swapped, list));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::drc::finding;
    use crate::fault::Severity;
    use serde_json::json;

    #[test]
    fn a_carried_finding_is_marked_and_one_worse_is_not() {
        let near = finding(
            Code::DrcEdgeClearance,
            Severity::Error,
            "b",
            vec!["b:P1/1".into()],
            "x".into(),
            json!({"distance_nm": 400_000}),
        );
        let worse = finding(
            Code::DrcEdgeClearance,
            Severity::Error,
            "b",
            vec!["b:P2/1".into()],
            "x".into(),
            json!({"distance_nm": 300_000}),
        );
        let mine = finding(
            Code::DrcClearance,
            Severity::Error,
            "b",
            vec!["b:R1/1".into(), "b:R2/1".into()],
            "x".into(),
            json!({"distance_nm": 1}),
        );
        let carried = vec![
            Carried {
                id: near.id.clone(),
                code: near.code,
                refs: near.refs.clone(),
                measured: Some(400_000),
            },
            Carried {
                id: worse.id.clone(),
                code: worse.code,
                refs: worse.refs.clone(),
                measured: Some(400_000),
            },
            Carried {
                id: "ffffffffffffffff".into(),
                code: Code::DrcEdgeClearance,
                refs: vec!["b:P3/1".into()],
                measured: Some(1),
            },
        ];
        let mut list = vec![near, worse, mine];
        let tally = mark_with(&carried, &Default::default(), &mut list);
        assert_eq!(list[0].from_source, Some(true));
        assert_eq!(
            (list[1].from_source, list[1].was),
            (Some(false), Some(400_000))
        );
        assert_eq!((list[2].from_source, list[2].was), (None, None));
        assert_eq!((tally.count, tally.cleared, tally.worse), (1, 1, 1));
        let text = serde_json::to_string(&list[2]).unwrap();
        assert!(!text.contains("from_source"), "{text}");
    }

    /// #1918: a finding naming a part whose footprint is another now is
    /// the source's no longer, whichever of its parts it is; swapped back
    /// it is again.
    #[test]
    fn a_swapped_footprint_takes_its_findings_from_the_source() {
        let c = |id: &str, refs: &[&str]| Carried {
            id: id.into(),
            code: Code::DrcClearance,
            refs: refs.iter().map(|r| (*r).to_owned()).collect(),
            measured: None,
        };
        let carried = [
            c("one", &["b:R1/1", "b:track/x"]),
            c("two", &["b:R2/1@p3", "b:R1#graphic/2"]),
            c("other", &["b:R10/1", "b:R2"]),
            c("deep", &["b:ch_a/r1/2"]),
            c("copper", &["b:via/x"]),
        ];
        let parts = |r1: &str, deep: &str| -> Footprints {
            [
                ("b:R1", r1),
                ("b:R2", "r0603"),
                ("b:R10", "r0603"),
                ("b:ch_a/r1", deep),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into()
        };
        let was = named(&carried, &parts("r0603", "r0603"));
        assert_eq!(was, parts("r0603", "r0603"));
        let now = |r1: &str, deep: &str| -> PartsNow {
            let part = |(k, footprint): (String, String)| {
                let part = PartNow {
                    footprint,
                    ..PartNow::default()
                };
                (k, part)
            };
            parts(r1, deep).into_iter().map(part).collect()
        };
        let gone = |now: &PartsNow| -> Vec<String> {
            swapped(&carried, Some(&was), now, &[])
                .into_iter()
                .collect()
        };
        assert!(gone(&now("r0603", "r0603")).is_empty());
        assert_eq!(gone(&now("r0805", "r0603")), ["one", "two"]);
        assert_eq!(gone(&now("r0603", "r0805")), ["deep"]);
        // A record from before it held them says nothing.
        assert!(swapped(&carried, None, &now("r0805", "r0805"), &[]).is_empty());
    }

    /// #1918: a finding that judges only what the placement holds stays
    /// the source's on another footprint: for every code a check raises,
    /// those of [`PLACEMENTS`] and no other.
    #[test]
    fn a_finding_of_the_placement_alone_outlives_a_swapped_footprint() {
        let was: Footprints = [("b:R1".to_owned(), "r0603".to_owned())].into();
        let stays = |code: Code, details: serde_json::Value, size: bool, turn: bool| -> bool {
            let severity = Severity::Warning;
            let f = finding(
                code,
                severity,
                "b",
                vec!["b:R1".into()],
                "x".into(),
                details,
            );
            let carried = carried_of(std::slice::from_ref(&f));
            let part = PartNow {
                footprint: "r0805".into(),
                size,
                turn,
            };
            let now = [("b:R1".to_owned(), part)].into();
            swapped(&carried, Some(&was), &now, &[f]).is_empty()
        };
        let small = |height: i64, stroke: i64| {
            json!({"height_nm": height, "height_min_nm": 1_000_000,
                "stroke_nm": stroke, "stroke_min_nm": 150_000})
        };
        let kept: Vec<Code> = crate::board::drc::RAISES
            .iter()
            .copied()
            .filter(|c| stays(*c, small(400_000, 150_000), true, true))
            .collect();
        let mut table: Vec<Code> = PLACEMENTS.iter().map(|(c, _)| *c).collect();
        table.sort_by_key(|c| format!("{c:?}"));
        let mut sorted = kept.clone();
        sorted.sort_by_key(|c| format!("{c:?}"));
        assert_eq!(sorted, table);
        // A size or turn the placement leaves out is the footprint's, and
        // the stroke always is.
        let small_text = Code::SilkTextSmall;
        assert!(!stays(small_text, small(400_000, 150_000), false, true));
        assert!(!stays(small_text, small(400_000, 100_000), true, true));
        assert!(!stays(small_text, small(1_000_000, 100_000), true, true));
        let turned = Code::DesignatorUnreadable;
        assert!(stays(turned, json!({}), false, true));
        assert!(!stays(turned, json!({}), true, false));
    }
}
