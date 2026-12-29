//! The schematic's requests: `layout`, `layout.place` (instructions,
//! moves and releases, with fixes when refused), `layout.instructions`,
//! `describe` and `render` (SVG, or PNG by resvg with the bundled font).
//! Writes are one logged, undoable change each, guarded by the block's
//! revision (the project's for a whole design).

use crate::design::BlockFiles;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::project::Project;
use crate::proto::Answer;
use crate::schem::{self, Fixes, Laid};
use crate::server::check_revision;
use crate::session::Session;
use crate::vocab::{Names, Released, Said};
use crate::write::{self, Writes};
use ryusch::input::Relayout;
use ryusch::layout::Instruction;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Inter Regular, the one face of every schematic.
pub const INTER: &[u8] = ryu_draw::font::INTER;

/// The blocks a request names: one block, else a design's (named, or the
/// project's only one), its root first.
pub(crate) fn blocks<'a>(
    p: &'a Project,
    design: Option<&str>,
    block: Option<&str>,
) -> Result<Vec<&'a BlockFiles>> {
    if let Some(b) = block {
        return Ok(vec![write::block(p, b)?]);
    }
    let d = crate::netlist::one_design(p, design)?;
    let root = crate::netlist::design_root(p, &d)?;
    p.conn
        .reached(&root)
        .into_iter()
        .map(|id| p.conn.block(id))
        .collect()
}

/// A block's summary after a layout: sheets with their scores, notes,
/// findings and whether its file was stale or invalid.
fn summary(p: &Project, b: &BlockFiles, laid: &Laid) -> Value {
    let (findings, lint_scores) = crate::schem::lint(laid, &crate::lint::prefs(p));
    // The rules' findings count, and cost their sheets, beside the lint's
    // (ryueda 18.D).
    let personal = crate::rulelang::layers::personal();
    let rules = crate::rulelang::block_findings(p, b, laid, personal.as_ref());
    let scores = crate::rulelang::scored(lint_scores, &rules);
    let sheets: Vec<Value> = laid
        .outcome
        .layout
        .sheets
        .iter()
        .map(|(id, s)| {
            json!({
                "sheet": id,
                "name": s.name,
                "score": scores.iter().find(|x| &x.sheet == id).map(|x| x.score),
            })
        })
        .collect();
    let mut v = json!({
        "block": b.id,
        "sheets": sheets,
        "findings": findings.len() + rules.len(),
        "notes": laid.outcome.notes,
    });
    if laid.stale {
        v["stale"] = json!(true);
    }
    if let Some(e) = &laid.invalid {
        v["invalid"] = json!(e);
    }
    let _ = p;
    v
}

/// `layout`: lays out a design's blocks (or one block) over their layout
/// files, writing those that change; `relayout` (`<block>` or
/// `<block>/<sheet>`) lays out from nothing what it names.
pub fn layout(
    session: &mut Session,
    design: Option<&str>,
    block: Option<&str>,
    relayout: Option<&str>,
    dry_run: bool,
    expected: Option<&str>,
    render: Option<RenderAsk>,
) -> Result<Answer> {
    if render.is_some() && !dry_run {
        return Err(Error::new(
            Code::InvalidParam,
            "a picture is of a dry run: give --dry-run with --render",
        )
        .with("param", "render"));
    }
    if render.is_some() && block.is_none() && relayout.is_none() {
        return Err(Error::new(
            Code::InvalidParam,
            "a picture is of one block: give --block or --relayout",
        )
        .with("param", "render"));
    }
    let p = session.project();
    let list = blocks(p, design, block)?;
    match (block, list.first()) {
        (Some(_), Some(b)) => check_revision(&format!("block {}", b.id), &b.revision, expected)?,
        _ => check_revision("the project", &p.revision, expected)?,
    }
    let fresh: Option<(Id, Option<String>)> = relayout
        .map(|r| -> Result<(Id, Option<String>)> {
            let (b, s) = match r.split_once('/') {
                Some((b, s)) => (b, Some(s.to_owned())),
                None => (r, None),
            };
            Ok((write::block(p, b)?.id.clone(), s))
        })
        .transpose()?;
    // The one block a picture is of: --block, else --relayout's.
    let pictured: Option<Id> = render.as_ref().and(match block {
        Some(_) => list.first().map(|b| b.id.clone()),
        None => fresh.as_ref().map(|(id, _)| id.clone()),
    });
    let mut picture_of = None;
    let mut writes = Writes::default();
    let mut out = Vec::new();
    for b in &list {
        let how = match &fresh {
            Some((id, None)) if *id == b.id => Relayout::Block,
            Some((id, Some(s))) if *id == b.id => {
                let sheet = match &b.layout {
                    Some(Ok(l)) => l
                        .sheets
                        .iter()
                        .find(|(k, v)| *k == s || v.name == *s)
                        .map(|(k, _)| k.clone()),
                    _ => None,
                }
                .ok_or_else(|| {
                    Error::new(Code::NotFound, format!("block {} has no sheet {s}", b.id))
                        .with("sheet", s)
                })?;
                Relayout::Sheet(sheet)
            }
            _ => Relayout::None,
        };
        let relaid = how != Relayout::None;
        let laid = schem::lay(p, b, None, &[], how)?;
        // Laid out again, a layout that breaks a hard rule is never
        // written (#1093), as `place` writes none.
        if relaid {
            let broken = ryusch::rules::check(&laid.built.input, &laid.outcome.layout);
            if !broken.is_empty() {
                let again: Vec<String> = laid
                    .outcome
                    .layout
                    .sheets
                    .keys()
                    .map(|s| format!("{}/{s}", b.id))
                    .collect();
                return Err(broken_rule(&broken).with("relayout", json!(again)));
            }
        }
        let text = schem::layout_text(&laid.outcome.layout);
        let path = schem::layout_path(&b.id);
        let now = session.snapshot().get(&path).map(|x| x.to_vec());
        let changed = now.as_deref() != Some(text.as_bytes());
        if changed && !dry_run {
            writes.0.push((path, Some(text)));
        }
        let mut v = summary(p, b, &laid);
        v["written"] = json!(changed && !dry_run);
        out.push(v);
        if pictured.as_ref() == Some(&b.id) {
            picture_of = Some(laid);
        }
    }
    if let Some(ask) = render {
        let laid = picture_of.ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                "the block to draw isn't among those laid out: give --block",
            )
            .with("param", "render")
        })?;
        let b = pictured
            .as_ref()
            .and_then(|id| p.conn.blocks.get(id))
            .expect("the block pictured is the project's");
        let looks = looks(
            p,
            b,
            &laid.built,
            &laid.outcome.layout,
            ryusch::style::Theme::Light,
        );
        let (mime, bytes, px) = picture(&laid, &[], &ask, &looks, None, "")?;
        let mut v = json!({"blocks": out, "dry_run": dry_run, "format": ask.format});
        if let Some(px) = px {
            v["scale"] = json!(px);
        }
        return Ok(Answer::bytes(v, mime, bytes));
    }
    if !writes.0.is_empty() {
        write::commit(session, "the layout", writes)?;
    }
    let p = session.project();
    for v in &mut out {
        let id = Id::parse(v["block"].as_str().expect("an ID"), "block")?;
        v["revision"] = json!(p.conn.block(&id)?.revision);
    }
    Ok(Answer::json(json!({"blocks": out, "dry_run": dry_run})))
}

/// The refusal of a layout that breaks a hard rule: the first in the
/// message, every one in `broken`.
fn broken_rule(broken: &[ryusch::rules::Violation]) -> Error {
    let first = broken.first().expect("a rule broken");
    Error::new(
        Code::LayoutRule,
        format!(
            "this layout would break a hard rule ({}): {}",
            first.rule, first.message
        ),
    )
    .with(
        "broken",
        json!(broken
            .iter()
            .map(|v| json!({"rule": v.rule, "sheet": v.sheet, "message": v.message, "refs": v.refs}))
            .collect::<Vec<_>>()),
    )
}

/// The fixes for a refusal of `batch`: batches that would hold.
fn fixes(
    names: &Names,
    existing: &BTreeMap<String, Instruction>,
    batch: &[(String, String)],
    e: &Error,
) -> Value {
    let ids: Vec<String> = e.details["instructions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let mut out: Vec<Vec<String>> = Vec::new();
    let new: Vec<&(String, String)> = batch.iter().collect();
    // The batch without what is refused.
    let without: Vec<String> = new
        .iter()
        .filter(|(id, _)| !ids.contains(id))
        .map(|(_, t)| t.clone())
        .collect();
    // Replacing an existing instruction: release its subjects first.
    for id in &ids {
        if let Some(old) = existing.get(id) {
            let subjects: Vec<String> = old.parts().iter().map(|k| names.part_text(k)).collect();
            // By its subjects where it has some, else (a net's style) by
            // its ID.
            let mut f = vec![if subjects.is_empty() {
                format!("release {id}")
            } else {
                format!("release {}", subjects.join(" "))
            }];
            f.extend(new.iter().map(|(_, t)| t.clone()));
            out.push(f);
        }
    }
    if e.code == Code::LayoutRule {
        for (id, t) in &new {
            if ids.contains(id) && t.starts_with("net ") && t.ends_with(" port") {
                let mut f = without.clone();
                f.push(format!("{} label", t.trim_end_matches(" port")));
                out.push(f);
            }
        }
    }
    // A conflict inside the batch: each of its instructions alone.
    let mine: Vec<&String> = ids
        .iter()
        .filter(|id| new.iter().any(|(b, _)| b == *id))
        .collect();
    if mine.len() > 1 {
        for keep in &mine {
            out.push(
                new.iter()
                    .filter(|(id, _)| id == *keep || !ids.contains(id))
                    .map(|(_, t)| t.clone())
                    .collect(),
            );
        }
    }
    if without.len() < new.len() {
        out.push(without);
    }
    // An empty batch is never a fix.
    out.retain(|f| !f.is_empty());
    distinct(&mut out);
    json!(out)
}

/// Drops every fix equal to one before it, keeping the first's place.
fn distinct(fixes: &mut Vec<Vec<String>>) {
    let mut seen = std::collections::BTreeSet::new();
    fixes.retain(|f| seen.insert(f.clone()));
}

/// `layout.place`: a batch of instructions (lasting, by text), moves
/// (applied once, their results held) and releases, all or nothing.
#[allow(clippy::too_many_arguments)]
pub fn place(
    session: &mut Session,
    block: &str,
    instructions: &[String],
    moves: &[String],
    dry_run: bool,
    tries: Fixes,
    expected: Option<&str>,
    render: Option<RenderAsk>,
) -> Result<Answer> {
    if render.is_some() && !dry_run {
        return Err(Error::new(
            Code::InvalidParam,
            "a picture is of a dry run: give --dry-run with --render",
        )
        .with("param", "render"));
    }
    let p = session.project();
    let b = write::block(p, block)?;
    check_revision(&format!("block {}", b.id), &b.revision, expected)?;
    let built = schem::build(p, b)?;
    let names = Names {
        p,
        b,
        built: &built,
    };
    let mut lasting: BTreeMap<String, Instruction> = match &b.layout {
        Some(Ok(l)) => l.instructions.clone(),
        _ => BTreeMap::new(),
    };
    let before = lasting.clone();
    let mut added = Vec::new();
    let mut released = Vec::new();
    // Sheets renamed: (index, by ID or name, new name).
    let mut renames: Vec<(usize, String, String)> = Vec::new();
    // What the released instructions placed, laid out again.
    let mut replace: Vec<String> = Vec::new();
    let mut batch: Vec<(String, String)> = Vec::new();
    for (i, text) in instructions.iter().enumerate() {
        let at = |e: Error| e.with("index", i).with("text", text.as_str());
        match names.read(text).map_err(at)? {
            Said::Release(said) => {
                for r in &said {
                    let gone: Vec<String> = lasting
                        .iter()
                        .filter(|(id, ins)| match r {
                            Released::Part(k) => crate::vocab::names(ins, k),
                            Released::Id(i) => *id == i,
                            // A net's style and its asked labels (plan 18.B).
                            Released::Net(n) => matches!(
                                ins,
                                Instruction::Net { net, .. } | Instruction::Label { net, .. }
                                    if net == n
                            ),
                        })
                        .map(|(id, _)| id.clone())
                        .collect();
                    if gone.is_empty() && !matches!(r, Released::Part(_)) {
                        let what = match r {
                            Released::Id(i) => format!("instruction {i}"),
                            Released::Net(n) => format!("instruction on net {}", names.net_text(n)),
                            Released::Part(_) => unreachable!(),
                        };
                        return Err(Error::new(
                            Code::NotFound,
                            format!("block {} has no {what} to release", b.id),
                        )
                        .with("index", i)
                        .with("text", text.as_str()));
                    }
                    for id in gone {
                        if let Some(ins) = lasting.remove(&id) {
                            replace.extend(ins.parts().iter().cloned());
                        }
                        released.push(id);
                    }
                }
            }
            Said::RenameSheet { from, to } => renames.push((i, from, to)),
            Said::Do(Instruction::Shift { .. }) => {
                return Err(
                    Error::new(Code::InvalidParam, "shift is a move: give it with --move")
                        .with("index", i)
                        .with("text", text.as_str()),
                );
            }
            Said::Do(ins) => {
                // Repeating an instruction changes nothing.
                if let Some((id, _)) = lasting.iter().find(|(_, x)| **x == ins) {
                    batch.push((id.clone(), text.clone()));
                    continue;
                }
                let id = ryusch::layout::next_id(lasting.keys());
                lasting.insert(id.clone(), ins);
                added.push(id.clone());
                batch.push((id, text.clone()));
            }
        }
    }
    let mut move_list = Vec::new();
    for (i, text) in moves.iter().enumerate() {
        match names
            .read(text)
            .map_err(|e| e.with("move", i).with("text", text.as_str()))?
        {
            Said::Do(Instruction::Title { .. }) | Said::Release(_) | Said::RenameSheet { .. } => {
                return Err(Error::new(
                    Code::InvalidParam,
                    "release, sheet rename and a region's title are instructions, not moves",
                )
                .with("move", i));
            }
            Said::Do(ins) => {
                move_list.push(ins);
                batch.push((format!("move {}", i + 1), text.clone()));
            }
        }
    }
    // Renamed sheets: the stored layout's sheet takes its new name, and
    // lasting sheet instructions follow it.
    let renamed_block;
    let b = if renames.is_empty() {
        b
    } else {
        let Some(Ok(mut l)) = b.layout.clone() else {
            return Err(Error::new(
                Code::NotFound,
                format!("block {} has no layout yet", b.id),
            ));
        };
        for (i, from, to) in &renames {
            let Some(id) = l
                .sheets
                .iter()
                .find(|(id, x)| *id == from || x.name == *from)
                .map(|(id, _)| id.clone())
            else {
                return Err(Error::new(
                    Code::NotFound,
                    format!("block {} has no sheet {from}", b.id),
                )
                .with("index", *i)
                .with("sheet", from.as_str()));
            };
            let old =
                std::mem::replace(&mut l.sheets.get_mut(&id).expect("found").name, to.clone());
            for ins in lasting.values_mut() {
                if let Instruction::Sheet { sheet, .. } = ins
                    && *sheet == old
                {
                    *sheet = to.clone();
                }
            }
        }
        let mut c = b.clone();
        c.layout = Some(Ok(l));
        renamed_block = c;
        &renamed_block
    };
    // A released instruction's part that a lasting one still names (the
    // part another is near, beside or aligned to) keeps its place: placed
    // again, or put back where it stood before, it carried the lasting
    // one's parts' places off with it (ryueda 15.E, #1481: a sheet thrown
    // 180 mm by a batch of releases).
    let still = |k: &str| {
        let part = k.split_once('/').map_or(k, |(p, _)| p);
        lasting.values().any(|i| crate::vocab::names(i, part))
    };
    replace.retain(|k| !still(k));
    replace.sort();
    replace.dedup();
    let relayout = if replace.is_empty() {
        Relayout::None
    } else {
        Relayout::Parts(replace)
    };
    // Where the released instructions' parts stood before them.
    let restore: BTreeMap<String, ryusch::layout::Placed> = match &b.layout {
        Some(Ok(l)) => released
            .iter()
            .filter_map(|id| l.before.get(id))
            .flat_map(|m| m.iter().map(|(k, x)| (k.clone(), x.clone())))
            .filter(|(k, _)| !still(k))
            .collect(),
        _ => BTreeMap::new(),
    };
    let laid = match schem::lay_restoring(p, b, Some(&lasting), &move_list, relayout, restore) {
        Ok(l) => l,
        Err(e) if matches!(e.code, Code::InstructionConflict | Code::LayoutRule) => {
            let f = fixes(&names, &before, &batch, &e);
            return Err(e.with("fixes", f));
        }
        Err(e) => return Err(e),
    };
    // A layout that breaks a hard rule is never written (the next read
    // would lay the block out from nothing, losing every earlier move).
    let broken = ryusch::rules::check(&laid.built.input, &laid.outcome.layout);
    if let Some(first) = broken.first() {
        let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
        let mut fixes: Vec<Vec<String>> = Vec::new();
        if texts.len() > 1 {
            fixes.push(texts[..texts.len() - 1].to_vec());
            fixes.extend(texts.iter().map(|t| vec![t.clone()]));
        }
        fixes.retain(|f| !f.is_empty());
        distinct(&mut fixes);
        // The layout on disk breaking that rule already (#1093): no batch
        // fixes it, laying the sheet out again does.
        let already = match &b.layout {
            Some(Ok(l)) => ryusch::rules::check(&laid.built.input, l)
                .iter()
                .any(|v| v.rule == first.rule),
            _ => false,
        };
        let mut e = broken_rule(&broken).with("fixes", json!(fixes));
        if already {
            let again = format!("{}/{}", b.id, first.sheet);
            e.message = format!(
                "{}; the layout on disk already breaks it: `ryueda layout --relayout {again}` lays it out again",
                e.message
            );
            e = e.with("relayout", json!([again]));
        }
        return Err(e);
    }
    let bid = b.id.clone();
    let mut laid = laid;
    // What each lasting instruction this batch added moved: where those
    // parts stood before it, which releasing it restores.
    if let Some(Ok(prev)) = &b.layout {
        let moved: BTreeMap<String, ryusch::layout::Placed> = prev
            .placed
            .iter()
            .filter(|(k, x)| laid.outcome.layout.placed.get(*k) != Some(*x))
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        if !moved.is_empty() {
            for id in &added {
                if lasting.contains_key(id) {
                    laid.outcome.layout.before.insert(id.clone(), moved.clone());
                }
            }
        }
    }
    let mut listing = listing(&names, &laid);
    // What changed nothing says so: a lasting instruction added in this
    // batch, a move.
    let prev = match &b.layout {
        Some(Ok(l)) => Some(l),
        _ => None,
    };
    for v in &mut listing {
        let id = v["id"].as_str().unwrap_or_default().to_owned();
        if added.contains(&id)
            && let Some(ins) = lasting.get(&id)
            && unchanged(&laid.built.input, prev, &laid.outcome.layout, ins)
        {
            v["unchanged"] = json!(true);
        }
    }
    let mut notes = serde_json::to_value(&laid.outcome.notes).unwrap_or(json!([]));
    for (i, ins) in move_list.iter().enumerate() {
        if unchanged(&laid.built.input, prev, &laid.outcome.layout, ins) {
            let mut n = json!({
                "code": "move_unchanged",
                "message": format!("move {} ({}) changed nothing", i + 1, names.text(ins)),
                "details": {"move": i + 1},
            });
            if let Err(why) = ryusch::instr::judge(&laid.built.input, &laid.outcome.layout, ins) {
                n["details"]["why"] = json!(why);
            }
            if let Some(b) = blocker(&laid, ins) {
                n["details"]["blocked"] = json!(b);
            }
            if let Some(a) = notes.as_array_mut() {
                a.push(n);
            }
        }
    }
    // A batch that costs a sheet more than 10 points says so, naming the
    // findings that grew (round 1, F5: moves scattered what they touched).
    // The layout as it was is laid out and judged while this one's fixes
    // are tried, and the description takes this one's lint (ryueda 25.D: a
    // drag's drop on 500 parts).
    let prefs = crate::lint::prefs(p);
    let personal = crate::rulelang::layers::personal();
    let drawn = show_layer(p, b, &mut laid, None)?;
    let (before, judged) = rayon::join(
        || {
            let was = schem::lay(p, b, None, &[], Relayout::None).ok()?;
            let (f0, l0) = crate::schem::lint(&was, &prefs);
            let r0 = crate::rulelang::block_findings(p, b, &was, personal.as_ref());
            let s0 = crate::rulelang::scored(l0, &r0);
            Some((f0, r0, s0))
        },
        || Judged::of(p, b, &laid, &prefs, personal.as_ref(), tries),
    );
    if let Some((f0, r0, s0)) = before {
        let (f1, r1, s1) = (&judged.linted, &judged.rules, &judged.scores);
        for after in s1 {
            let Some(before) = s0.iter().find(|x| x.sheet == after.sheet) else {
                continue;
            };
            if i64::from(before.score) - i64::from(after.score) <= 10 {
                continue;
            }
            let points = |f: &[ryusch::lint::Finding], code: &str| -> i64 {
                f.iter()
                    .filter(|x| x.sheet == after.sheet && x.code == code)
                    .map(|x| x.points)
                    .sum()
            };
            let rule_points = |f: &[crate::rulelang::Found], code: &str| -> i64 {
                f.iter()
                    .filter(|x| {
                        x.sheet == after.sheet
                            && x.code == code
                            && x.severity != crate::rulelang::rule::Severity::Preference
                    })
                    .map(|x| x.points)
                    .sum()
            };
            let mut codes: Vec<&str> = f1.iter().map(|x| x.code).collect();
            codes.sort_unstable();
            codes.dedup();
            let mut grew: Vec<String> = codes
                .into_iter()
                .filter_map(|c| {
                    let (a, z) = (points(&f0, c), points(f1, c));
                    (z > a).then(|| format!("{c} {a} -> {z}"))
                })
                .collect();
            let mut user: Vec<&str> = r1.iter().map(|x| x.code.as_str()).collect();
            user.sort_unstable();
            user.dedup();
            grew.extend(user.into_iter().filter_map(|c| {
                let (a, z) = (rule_points(&r0, c), rule_points(r1, c));
                (z > a).then(|| format!("{c} {a} -> {z}"))
            }));
            if let Some(a) = notes.as_array_mut() {
                a.push(json!({
                    "code": "move_costly",
                    "message": format!(
                        "sheet {} scores {} after this, from {} ({})",
                        after.sheet,
                        after.score,
                        before.score,
                        grew.join(", ")
                    ),
                    "details": {"sheet": after.sheet, "before": before.score, "after": after.score},
                }));
            }
        }
    }
    let mut v = json!({
        "block": bid,
        "added": added,
        "released": released,
        "instructions": listing,
        "notes": notes,
        "dry_run": dry_run,
    });
    if tries == Fixes::Untried {
        v["fixes_checked"] = json!(false);
    }
    // One shape with describe's: the block's description and its scores,
    // written or not.
    let mut description = described(p, b, &laid, None, drawn, judged)?;
    let scores: Vec<Value> = description["sheets"]
        .as_array()
        .map(|a| a.iter().map(|s| s["measures"].clone()).collect())
        .unwrap_or_default();
    v["scores"] = json!(scores);
    if dry_run {
        v["description"] = json!({"blocks": [description]});
        if let Some(ask) = render {
            let looks = looks(
                p,
                b,
                &laid.built,
                &laid.outcome.layout,
                ryusch::style::Theme::Light,
            );
            let (mime, bytes, px) = picture(&laid, &[], &ask, &looks, None, "")?;
            v["format"] = json!(ask.format);
            if let Some(px) = px {
                v["scale"] = json!(px);
            }
            return Ok(Answer::bytes(v, mime, bytes));
        }
        return Ok(Answer::json(v));
    }
    let mut w = Writes::default();
    w.0.push((
        schem::layout_path(&bid),
        Some(schem::layout_text(&laid.outcome.layout)),
    ));
    write::commit(session, &format!("block {bid}'s layout"), w)?;
    v["revision"] = json!(session.project().conn.block(&bid)?.revision);
    description["revision"] = v["revision"].clone();
    v["description"] = json!({"blocks": [description]});
    Ok(Answer::json(v))
}

/// Each lasting instruction as text, with whether it holds as the lint
/// sees the drawing, and why not.
fn listing(names: &Names, laid: &Laid) -> Vec<Value> {
    laid.outcome
        .layout
        .instructions
        .iter()
        .map(|(id, i)| {
            let verdict = ryusch::instr::verdict(&laid.built.input, &laid.outcome.layout, id, i);
            let mut v = json!({
                "id": id,
                "text": names.text(i),
                "holds": verdict == ryusch::instr::Verdict::Held,
                "state": verdict.state(),
            });
            v["refs"] = json!(instruction_refs(names, laid, i));
            if let Some(why) = verdict.why() {
                v["why"] = json!(match blocker(laid, i) {
                    Some(b) => format!("{why}; {b}"),
                    None => why.to_owned(),
                });
                // A net asked for as wires says why the engine gave them up,
                // and what that names (ryueda 15.E, #1481 item 3).
                if let Instruction::Net { net, .. } = i
                    && let Some(n) = laid.outcome.notes.iter().find(|n| {
                        n.code == "net_style_not_held" && n.details["net"] == net.as_str()
                    })
                {
                    if let Some(w) = n.details["why"].as_str() {
                        v["why"] = json!(format!("{why}: {w}"));
                    }
                    v["wire"] = n.details.clone();
                }
            }
            v
        })
        .collect()
}

/// What an instruction speaks of, by reference path: a net
/// instruction's net, else its parts and the part or pin it is relative
/// to (named, by region or by pin), sorted, each once.
fn instruction_refs(names: &Names, laid: &Laid, ins: &Instruction) -> Vec<String> {
    let block = &names.b.id;
    let mut out: Vec<String> = match ins {
        Instruction::Net { net, .. } => vec![schem::ref_path(block, net)],
        _ => ins
            .subjects()
            .into_iter()
            .flat_map(|s| ryusch::instr::parts_named(&laid.built.input, s))
            .map(|p| schem::ref_path(block, &laid.built.input.parts[p].key))
            .collect(),
    };
    out.sort();
    out.dedup();
    out
}

/// What the engine found standing where `ins` wanted one of its parts.
fn blocker(laid: &Laid, ins: &Instruction) -> Option<String> {
    ins.parts()
        .iter()
        .flat_map(|s| ryusch::instr::parts_named(&laid.built.input, s))
        .find_map(|p| {
            laid.outcome
                .blocked
                .get(&laid.built.input.parts[p].key)
                .cloned()
        })
}

/// Whether what `ins` speaks of is drawn as it was: its parts' places, or
/// a net's wires and labels.
fn unchanged(
    block: &ryusch::input::Block,
    before: Option<&ryusch::layout::Layout>,
    after: &ryusch::layout::Layout,
    ins: &Instruction,
) -> bool {
    let Some(before) = before else {
        return false;
    };
    if let Instruction::Net { net, .. } = ins {
        return before.routes.get(net) == after.routes.get(net)
            && before.labels.get(net) == after.labels.get(net);
    }
    ins.parts()
        .iter()
        .flat_map(|s| ryusch::instr::parts_named(block, s))
        .all(|p| {
            let k = &block.parts[p].key;
            before
                .placed
                .get(k)
                .map(|x| (&x.sheet, x.at, x.rotation, x.mirror))
                == after
                    .placed
                    .get(k)
                    .map(|x| (&x.sheet, x.at, x.rotation, x.mirror))
        })
}

/// `layout.instructions`: a block's lasting instructions, as text.
pub fn instructions(p: &Project, block: &str) -> Result<Value> {
    let b = write::block(p, block)?;
    let laid = schem::lay(p, b, None, &[], Relayout::None)?;
    let names = Names {
        p,
        b,
        built: &laid.built,
    };
    Ok(json!({"block": b.id, "instructions": listing(&names, &laid), "revision": b.revision}))
}

/// `describe`: each block's sheets in relative terms, its idioms and
/// instructions, lint and scores; one sheet (by ID or name) when asked.
pub fn describe(
    p: &Project,
    design: Option<&str>,
    block: Option<&str>,
    sheet: Option<&str>,
) -> Result<Value> {
    let mut out = Vec::new();
    for b in blocks(p, design, block)? {
        let mut laid = schem::lay(p, b, None, &[], Relayout::None)?;
        out.push(block_description(p, b, &mut laid, sheet)?);
    }
    Ok(json!({"blocks": out}))
}

/// One block's description as `describe` gives it, from a layout: the
/// one shape `describe` and `place` answer in.
fn block_description(
    p: &Project,
    b: &BlockFiles,
    laid: &mut Laid,
    sheet: Option<&str>,
) -> Result<Value> {
    let drawn = show_layer(p, b, laid, None)?;
    let prefs = crate::lint::prefs(p);
    let personal = crate::rulelang::layers::personal();
    let judged = Judged::of(p, b, laid, &prefs, personal.as_ref(), Fixes::Tried);
    described(p, b, laid, sheet, drawn, judged)
}

/// A laid out block's findings and scores, their fixes tried or not
/// (`tries`).
struct Judged {
    tries: Fixes,
    /// The lint's findings, their fixes untried.
    linted: Vec<ryusch::lint::Finding>,
    /// The rules' findings (ryueda 18.D).
    rules: Vec<crate::rulelang::Found>,
    /// The sheets' scores with the rules' findings.
    scores: Vec<ryusch::lint::Score>,
    /// `linted` with the fixes that hold; whether each's were tried, and
    /// those withheld ([`schem::checked_findings_of`]).
    findings: Vec<ryusch::lint::Finding>,
    checked: Vec<bool>,
    withheld: Vec<Vec<schem::Withheld>>,
}

impl Judged {
    fn of(
        p: &Project,
        b: &BlockFiles,
        laid: &Laid,
        prefs: &ryusch::lint::Prefs,
        personal: Option<&Value>,
        tries: Fixes,
    ) -> Judged {
        let rules = crate::rulelang::block_findings(p, b, laid, personal);
        // Every fix tried by a dry run first, unless asked not to: those
        // that don't hold aren't offered. One lint gives the findings and
        // the scores (#1892).
        let (linted, scores) = crate::schem::lint(laid, prefs);
        let (findings, checked, withheld) =
            schem::checked_findings_of(laid, prefs, linted.clone(), tries);
        Judged {
            tries,
            scores: crate::rulelang::scored(scores, &rules),
            linted,
            rules,
            findings,
            checked,
            withheld,
        }
    }
}

/// The description of `laid`, judged, its designators those of the layer
/// `drawn` ([`show_layer`]).
fn described(
    p: &Project,
    b: &BlockFiles,
    laid: &Laid,
    sheet: Option<&str>,
    (layers, shown): (Vec<schem::Layer>, Option<schem::Layer>),
    judged: Judged,
) -> Result<Value> {
    let Judged {
        tries,
        rules,
        scores,
        findings,
        checked,
        withheld,
        ..
    } = judged;
    let mut d = ryusch::describe::describe(&laid.built.input, &laid.outcome, &findings, &scores);
    let unchecked: Vec<(&str, &str, &Vec<String>)> = findings
        .iter()
        .zip(&checked)
        .filter(|(_, ok)| !**ok)
        .map(|(f, _)| (f.code, f.sheet.as_str(), &f.refs))
        .collect();
    let names = Names {
        p,
        b,
        built: &laid.built,
    };
    if let Some(list) = d["instructions"].as_array_mut() {
        for v in list {
            let id = v["id"].as_str().unwrap_or_default().to_owned();
            if let Some(i) = laid.outcome.layout.instructions.get(&id) {
                v["text"] = json!(names.text(i));
            }
        }
    }
    // Each net's level (ryueda 18.E), from the designs that place the block.
    let levels = crate::netlist::block_levels(p, &b.id);
    if let Some(sheets) = d["sheets"].as_array_mut() {
        for s in sheets {
            for n in s["nets"].as_array_mut().into_iter().flatten() {
                if let Some(key) = n["net"].as_str().map(str::to_owned)
                    && let Some(l) = levels.get(&key)
                {
                    crate::netlist::level_fields(n, l);
                }
            }
        }
    }
    // Findings' fixes in the agent's names, ready to send.
    if let Some(sheets) = d["sheets"].as_array_mut() {
        for s in sheets {
            let sid = s["sheet"].as_str().unwrap_or_default().to_owned();
            if let Some(found) = s["findings"].as_array_mut() {
                for r in rules.iter().filter(|r| r.sheet == sid) {
                    let mut v = crate::rulelang::finding_json(r);
                    if !r.fixes.is_empty() {
                        v["fixes"] = json!(names.fixes(&r.fixes));
                    }
                    if let Ok(i) = serde_json::from_value::<ryusch::layout::Instruction>(
                        r.details["instruction"].clone(),
                    ) {
                        v["details"]["instruction"] = json!(names.text(&i));
                    }
                    found.push(v);
                }
            }
            if let Some(found) = s["findings"].as_array_mut() {
                for f in found {
                    let past = unchecked.iter().any(|(code, sheet, refs)| {
                        f["code"] == *code && *sheet == sid && f["refs"] == json!(refs)
                    });
                    // Untried fixes all say so, a rule's too.
                    let untried = tries == Fixes::Untried
                        && f["fixes"].as_array().is_some_and(|x| !x.is_empty());
                    if past || untried {
                        f["fixes_checked"] = json!(false);
                    }
                    names.fixes_in(f);
                    // Fixes withheld for their cost, each with why (plan
                    // 3.A).
                    let held: Vec<Value> = findings
                        .iter()
                        .zip(&withheld)
                        .filter(|(x, w)| {
                            !w.is_empty()
                                && f["code"] == x.code
                                && x.sheet == sid
                                && f["refs"] == json!(x.refs)
                        })
                        .flat_map(|(_, w)| w.iter())
                        .map(|(batch, why)| {
                            let text = names.fixes(std::slice::from_ref(batch));
                            json!({"fix": text.first().cloned().unwrap_or_default(), "why": why})
                        })
                        .collect();
                    if !held.is_empty() {
                        f["withheld"] = json!(held);
                    }
                }
            }
        }
    }
    if let Some(s) = sheet {
        let sheets = d["sheets"].as_array().cloned().unwrap_or_default();
        let kept: Vec<Value> = sheets
            .into_iter()
            .filter(|x| x["sheet"] == s || x["name"] == s)
            .collect();
        if kept.is_empty() {
            return Err(
                Error::new(Code::NotFound, format!("block {} has no sheet {s}", b.id))
                    .with("sheet", s),
            );
        }
        d["sheets"] = json!(kept);
    }
    d["block_id"] = json!(b.id);
    if layers.len() > 1 {
        d["layers"] = json!(layers.iter().map(schem::Layer::to_json).collect::<Vec<_>>());
    }
    if let Some(l) = shown.filter(|_| layers.len() > 1) {
        d["layer"] = l.to_json();
    }
    d["revision"] = json!(b.revision);
    if laid.stale {
        d["stale"] = json!(true);
    }
    if let Some(e) = &laid.invalid {
        d["invalid"] = json!(e);
    }
    Ok(d)
}

/// How `render` answers.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Svg,
    Png,
}

/// A picture asked of a dry run (`place --dry-run --render FILE`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RenderAsk {
    pub format: Format,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fit: bool,
    /// One sheet (by ID or name), else the whole canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
}

/// Each sheet's look in `theme` for block `b` built as `built` and laid
/// out as `layout` (plan 2.E).
pub fn looks(
    p: &Project,
    b: &BlockFiles,
    built: &schem::Built,
    layout: &ryusch::layout::Layout,
    theme: ryusch::style::Theme,
) -> BTreeMap<String, ryusch::style::Look> {
    let layers = crate::cascade::Layers::of(p);
    let objects = crate::cascade::objects(p, b, built);
    layout
        .sheets
        .iter()
        .map(|(sid, s)| {
            (
                sid.clone(),
                crate::cascade::look(&layers, &objects, built, (sid, &s.name), theme),
            )
        })
        .collect()
}

/// A layout drawn as `render` draws it, in `looks`: the bytes, their
/// type, and the scale used (PNG).
/// `view`: `None` crops by `ask.fit`; `Some` the box given (`render
/// --frame`'s), `Some(None)` the whole canvas.
fn picture(
    laid: &Laid,
    refs: &[&str],
    ask: &RenderAsk,
    looks: &BTreeMap<String, ryusch::style::Look>,
    view: Option<Option<ryusch::geom::Rect>>,
    overlay: &str,
) -> Result<(&'static str, Vec<u8>, Option<f32>)> {
    let layout = &laid.outcome.layout;
    let one: Vec<String> = match &ask.sheet {
        None => Vec::new(),
        Some(s) => vec![
            layout
                .sheets
                .iter()
                .find(|(k, v)| *k == s || v.name == *s)
                .map(|(k, _)| k.clone())
                .ok_or_else(|| {
                    Error::new(Code::NotFound, format!("the layout has no sheet {s}"))
                        .with("sheet", s.as_str())
                })?,
        ],
    };
    let refs: Vec<&str> = if one.is_empty() {
        refs.to_vec()
    } else {
        one.iter().map(String::as_str).collect()
    };
    let look_of = |sid: &str| looks.get(sid).cloned().unwrap_or_default();
    let mut svg = match view {
        None => ryusch::svg::draw_looks(&laid.built.input, layout, &refs, ask.fit, &look_of),
        Some(v) => ryusch::svg::draw_within(
            &laid.built.input,
            layout,
            &refs,
            v,
            &look_of,
            &|sid, look| ryusch::paint::sheet_in(&laid.built.input, layout, sid, look),
            None,
        ),
    };
    if !overlay.is_empty()
        && let Some(end) = svg.rfind("</svg>")
    {
        svg.insert_str(end, overlay);
    }
    encoded(svg, ask.format, ask.scale)
}

/// An SVG as `format`: itself, or a PNG at `scale` pixels a millimetre
/// (4 by default).
pub(crate) fn encoded(
    svg: String,
    format: Format,
    scale: Option<f32>,
) -> Result<(&'static str, Vec<u8>, Option<f32>)> {
    Ok(match format {
        Format::Svg => ("image/svg+xml", svg.into_bytes(), None),
        Format::Png => {
            let px = scale.unwrap_or(4.0);
            if !(0.5..=40.0).contains(&px) {
                return Err(Error::new(
                    Code::InvalidParam,
                    "scale is 0.5 to 40 pixels per millimetre",
                )
                .with("param", "scale"));
            }
            ("image/png", png(&svg, px)?, Some(px))
        }
    })
}

/// SVG to PNG at `px_per_mm`, with Inter alone for text (Regular, and
/// SemiBold for `font-weight="600"`).
pub fn png(svg: &str, px_per_mm: f32) -> Result<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    let mut opt = usvg::Options {
        font_family: "Inter".into(),
        ..usvg::Options::default()
    };
    let db = std::sync::Arc::make_mut(&mut opt.fontdb);
    db.load_font_data(INTER.to_vec());
    db.load_font_data(ryu_draw::font::INTER_SEMIBOLD.to_vec());
    let tree = usvg::Tree::from_str(svg, &opt)
        .map_err(|e| Error::new(Code::Internal, format!("the SVG doesn't read: {e}")))?;
    // usvg reads millimetres at 96 per inch.
    let k = px_per_mm / (96.0 / 25.4);
    let size = tree.size();
    let (w, h) = (
        (size.width() * k).ceil() as u32,
        (size.height() * k).ceil() as u32,
    );
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 200_000_000 {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{w}x{h} pixels is no image to make; choose another scale"),
        )
        .with("param", "scale"));
    }
    let mut pixmap = tiny_skia::Pixmap::new(w, h).expect("a size checked above");
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(k, k),
        &mut pixmap.as_mut(),
    );
    // resvg draws no raster image (built without `raster-images`): each
    // logo is drawn here (plan 18.A).
    let [vx, vy] = view_origin(svg);
    for ([x, y, w, h], bytes) in svg_images(svg) {
        let Ok(img) = tiny_skia::Pixmap::decode_png(&bytes) else {
            continue;
        };
        let (sx, sy) = (
            w * px_per_mm / img.width() as f32,
            h * px_per_mm / img.height() as f32,
        );
        pixmap.draw_pixmap(
            0,
            0,
            img.as_ref(),
            &tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Bilinear,
                ..tiny_skia::PixmapPaint::default()
            },
            tiny_skia::Transform::from_row(
                sx,
                0.0,
                0.0,
                sy,
                (x - vx) * px_per_mm,
                (y - vy) * px_per_mm,
            ),
            None,
        );
    }
    pixmap
        .encode_png()
        .map_err(|e| Error::new(Code::Internal, format!("PNG: {e}")))
}

/// The `<image>`s ryusch writes (one a line, its attributes in one
/// order): each box in the SVG's user units (millimetres) and its PNG.
fn svg_images(svg: &str) -> Vec<([f32; 4], Vec<u8>)> {
    let attr = |line: &str, name: &str| -> Option<String> {
        let key = format!(" {name}=\"");
        let start = line.find(&key)? + key.len();
        let end = line[start..].find('"')? + start;
        Some(line[start..end].to_owned())
    };
    svg.lines()
        .filter(|l| l.starts_with("<image "))
        .filter_map(|l| {
            let n = |k: &str| attr(l, k)?.parse::<f32>().ok();
            let data = attr(l, "href")?;
            let png =
                crate::title_block::base64_decode(data.strip_prefix("data:image/png;base64,")?)?;
            Some(([n("x")?, n("y")?, n("width")?, n("height")?], png))
        })
        .collect()
}

/// The SVG's view box's origin, in its user units.
fn view_origin(svg: &str) -> [f32; 2] {
    svg.split_once("viewBox=\"")
        .and_then(|(_, r)| r.split_once('"'))
        .map(|(v, _)| {
            let mut it = v.split(' ').filter_map(|x| x.parse::<f32>().ok());
            [it.next().unwrap_or(0.0), it.next().unwrap_or(0.0)]
        })
        .unwrap_or([0.0, 0.0])
}

/// The layers of block `b` and the one `layer` names (its instance path
/// or stack path, `<design>:` before either), else the first; `None` for
/// a block no design places.
pub(crate) fn pick_layer(
    p: &Project,
    b: &BlockFiles,
    layer: Option<&str>,
) -> Result<(Vec<schem::Layer>, Option<schem::Layer>)> {
    let all = schem::layers(p, &b.id);
    let chosen = match layer {
        Some(t) => Some(all.iter().find(|l| l.named(t)).cloned().ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("block {} has no layer {t} in any design", b.id),
            )
            .with("layer", t)
            .with(
                "layers",
                all.iter().map(schem::Layer::to_json).collect::<Vec<_>>(),
            )
        })?),
        None => all.first().cloned(),
    };
    Ok((all, chosen))
}

/// The layer of block `b` drawn ([`pick_layer`]); its designators go on
/// `laid`'s parts.
pub(crate) fn show_layer(
    p: &Project,
    b: &BlockFiles,
    laid: &mut Laid,
    layer: Option<&str>,
) -> Result<(Vec<schem::Layer>, Option<schem::Layer>)> {
    let (all, chosen) = pick_layer(p, b, layer)?;
    if let Some(l) = &chosen {
        laid.built.designators(&l.refdes);
    }
    Ok((all, chosen))
}

/// `render`: a block's canvas (its sheets side by side) or one sheet, as
/// SVG or PNG; bytes after the answer. A block a design places several
/// times (a stack's layers) draws one occurrence's designators: `layer`'s,
/// else the first's; the answer lists them all.
#[allow(clippy::too_many_arguments)]
pub fn render(
    p: &Project,
    design: Option<&str>,
    block: Option<&str>,
    sheet: Option<&str>,
    layer: Option<&str>,
    format: Format,
    scale: Option<f32>,
    fit: bool,
    theme: ryusch::style::Theme,
    frames: &[&Project],
    comments: bool,
    paper: Option<bool>,
    dates: &crate::title_block::Dates,
) -> Result<Answer> {
    frame_needs_fit(frames, fit)?;
    // Each sheet on its paper (plan 18.A): the default without --fit;
    // --frame crops, so draws none.
    // Comment pins are placed on the frameless canvas (ryueda 19.A).
    let paper = paper.unwrap_or(!fit && !comments);
    if paper && comments {
        return Err(Error::new(
            Code::InvalidParam,
            "--comments marks the frameless canvas; it draws no paper",
        )
        .with("param", "paper"));
    }
    if paper && !frames.is_empty() {
        return Err(
            Error::new(Code::InvalidParam, "--frame crops; it draws no paper")
                .with("param", "paper"),
        );
    }
    let b = blocks(p, design, block)?[0];
    let mut laid = schem::lay(p, b, None, &[], Relayout::None)?;
    let (layers, shown) = show_layer(p, b, &mut laid, layer)?;
    let layout = &laid.outcome.layout;
    let which: Vec<String> = match sheet {
        Some(s) => vec![
            layout
                .sheets
                .iter()
                .find(|(k, v)| *k == s || v.name == s)
                .map(|(k, _)| k.clone())
                .ok_or_else(|| {
                    Error::new(Code::NotFound, format!("block {} has no sheet {s}", b.id))
                        .with("sheet", s)
                })?,
        ],
        None => Vec::new(),
    };
    let refs: Vec<&str> = which.iter().map(String::as_str).collect();
    let mut v = json!({
        "block": b.id,
        "sheets": if which.is_empty() { layout.sheets.keys().cloned().collect() } else { which.clone() },
        "format": format,
        "theme": theme,
        "revision": b.revision,
        "layers": layers.iter().map(schem::Layer::to_json).collect::<Vec<_>>(),
    });
    if let Some(l) = &shown {
        v["layer"] = l.to_json();
    }
    if laid.stale {
        v["stale"] = json!(true);
    }
    let looks = looks(p, b, &laid.built, &laid.outcome.layout, theme);
    let view = if frames.is_empty() {
        None
    } else {
        let sid = which.first().ok_or_else(|| {
            Error::new(Code::InvalidParam, "--frame crops one --sheet").with("param", "frame")
        })?;
        Some(framed(
            &laid,
            &frame_layouts(frames, &b.id, shown.as_ref()),
            sid,
        ))
    };
    let overlay = if comments {
        comment_marks(p, &b.id, &laid, &refs)
    } else {
        String::new()
    };
    v["paper"] = json!(paper);
    let (mime, bytes, px) = if paper {
        let look_of = |sid: &str| looks.get(sid).cloned().unwrap_or_default();
        let svg = ryusch::svg::draw_on_paper(
            &laid.built.input,
            &laid.outcome.layout,
            &refs,
            &look_of,
            &|sid, look| {
                ryusch::paint::sheet_in(&laid.built.input, &laid.outcome.layout, sid, look)
            },
            &|sid| {
                let look = look_of(sid);
                let (size, origin, items) =
                    crate::scene::sheet_paper(p, b, &laid, shown.as_ref(), sid, &look, dates);
                ryusch::svg::SheetPaper {
                    size,
                    origin,
                    items,
                }
            },
        );
        encoded(svg, format, scale)?
    } else {
        picture(
            &laid,
            &refs,
            &RenderAsk {
                format,
                scale,
                fit,
                sheet: None,
            },
            &looks,
            view,
            &overlay,
        )?
    };
    if let Some(px) = px {
        v["scale"] = json!(px);
    }
    Ok(Answer::bytes(v, mime, bytes))
}

/// Open comments' and assumptions' pins on block `block`'s sheets
/// `which` (all when empty), as SVG drawn over a picture of them (ryueda
/// 19.A): a ring 2 mm across each pin's centre with its comment's number
/// beside it, an area's outline; comments blue, assumptions amber.
fn comment_marks(p: &Project, block: &crate::id::Id, laid: &Laid, which: &[&str]) -> String {
    use std::fmt::Write as _;
    let numbers = crate::comment::numbers(p);
    let owners = crate::comment::Owners::default();
    let layout = &laid.outcome.layout;
    let (mut comments, mut assumptions) = (String::new(), String::new());
    for (cid, l) in &p.comments {
        let (Ok(c), Some(n)) = (&l.item, numbers.get(cid)) else {
            continue;
        };
        let out = if c.kind == crate::comment::Type::Assumption {
            &mut assumptions
        } else {
            &mut comments
        };
        for pin in &c.pins {
            let at = crate::comment::place(p, &owners, pin);
            let (Some(sheet), true) = (at["sheet"].as_str(), at["block"] == block.as_str()) else {
                continue;
            };
            if !which.is_empty() && !which.contains(&sheet) {
                continue;
            }
            let Ok([[x0, y0], [x1, y1]]) =
                serde_json::from_value::<[[i64; 2]; 2]>(at["box"].clone())
            else {
                continue;
            };
            let point = |x: i64, y: i64| {
                ryusch::svg::picture_point(&laid.built.input, layout, which, sheet, [x, y])
            };
            let (Some(a), Some(z), Some(m)) = (
                point(x0, y0),
                point(x1, y1),
                point(x0 + (x1 - x0) / 2, y0 + (y1 - y0) / 2),
            ) else {
                continue;
            };
            if at["area"] == true {
                let _ = writeln!(
                    out,
                    "<rect x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"{:.3}\" fill=\"none\" stroke-width=\"0.4\"/>",
                    a[0].min(z[0]),
                    a[1].min(z[1]),
                    (z[0] - a[0]).abs(),
                    (z[1] - a[1]).abs()
                );
            }
            let _ = writeln!(
                out,
                "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"2\" fill=\"none\" stroke-width=\"0.5\"/>\n<text x=\"{:.3}\" y=\"{:.3}\" font-size=\"3\" font-weight=\"600\" stroke=\"none\">{n}</text>",
                m[0],
                m[1],
                m[0] + 2.4,
                m[1] - 2.4
            );
        }
    }
    let mut svg = String::new();
    for (name, colour, body) in [
        ("comments", "#1f6feb", comments),
        ("assumptions", "#b26b00", assumptions),
    ] {
        if !body.is_empty() {
            let _ = write!(
                svg,
                "<g data-layer=\"{name}\" stroke=\"{colour}\" fill=\"{colour}\">\n{body}</g>\n"
            );
        }
    }
    svg
}

/// `render`'s `frame` crops a fitted picture: refused without `fit`, over
/// the protocol as the CLI refuses `--frame` without `--fit`.
pub fn frame_needs_fit(frames: &[&Project], fit: bool) -> Result<()> {
    if frames.is_empty() || fit {
        Ok(())
    } else {
        Err(Error::new(Code::InvalidParam, "--frame needs --fit").with("param", "frame"))
    }
}

/// The view `render --fit --frame` crops sheet `sheet` to: what it draws
/// in `laid` and in each of `others` (the frame revisions' layouts of the
/// same block, `None` where a revision hasn't it), each from the sheet's
/// corner ([`ryusch::svg::drawn_on`]), unioned and placed where the sheet
/// is in `laid`. `None` when none of them draws it.
pub fn framed(laid: &Laid, others: &[Option<Laid>], sheet: &str) -> Option<ryusch::geom::Rect> {
    let at = laid.outcome.layout.sheets.get(sheet)?.at;
    std::iter::once(laid)
        .chain(others.iter().flatten())
        .filter_map(|l| ryusch::svg::drawn_on(&l.built.input, &l.outcome.layout, sheet))
        .reduce(ryusch::geom::Rect::union)
        .map(|r| r.shift(at))
}

/// The frame revisions' layouts of block `b`, with the designators of
/// the layer `shown` draws.
pub fn frame_layouts(
    frames: &[&Project],
    b: &crate::id::Id,
    shown: Option<&schem::Layer>,
) -> Vec<Option<Laid>> {
    frames
        .iter()
        .map(|p| crate::compare::laid_then(p, b, shown))
        .collect()
}

/// The layout writes a connectivity write needs: every laid out block
/// whose drawing it changes (its parts, pins, nets or paper) laid out
/// again over its file, but those whose layout path is in `written` (the
/// write lays them out itself: a design import's every sheet). A file
/// stale from outside stays as it is.
pub fn keep_current(
    before: &Project,
    after: &Project,
    written: &std::collections::BTreeSet<&str>,
) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    // A board write carries the design whole: no drawing changes (ryueda
    // 21.B).
    if after.shares_design(before) {
        return out;
    }
    for (id, b) in &after.conn.blocks {
        if written.contains(schem::layout_path(id).as_str()) {
            continue;
        }
        let Some(Ok(_)) = &b.layout else { continue };
        let Ok(now) = schem::build(after, b) else {
            continue;
        };
        let old = before
            .conn
            .blocks
            .get(id)
            .and_then(|old| schem::build(before, old).ok());
        if old.as_ref().is_some_and(|x| x.input == now.input) {
            continue;
        }
        // Parts a rule now steers (ryueda 18.D: instructions derived anew)
        // are placed again; everything else is kept.
        let steered: Vec<String> = old
            .map(|old| {
                now.input
                    .derived
                    .iter()
                    .filter(|d| !old.input.derived.contains(d))
                    .flat_map(|d| d.instruction.parts().iter().cloned())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default();
        let relayout = if steered.is_empty() {
            Relayout::None
        } else {
            Relayout::Parts(steered)
        };
        let Ok(laid) = schem::lay(after, b, None, &[], relayout) else {
            continue;
        };
        // A layout that read as broken is written once the lay-out keeps
        // every hard rule: the write heals the file (ryueda 21.A, #802).
        // One still broken is never written (#1093).
        let heals = laid.invalid.is_some()
            && ryusch::rules::check(&laid.built.input, &laid.outcome.layout).is_empty();
        if laid.invalid.is_none() || heals {
            out.push((
                schem::layout_path(id),
                Some(schem::layout_text(&laid.outcome.layout)),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_draws_the_svgs_images() {
        let mut red = resvg::tiny_skia::Pixmap::new(2, 2).unwrap();
        red.fill(resvg::tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let logo = ryusch::svg::base64(&red.encode_png().unwrap());
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" width=\"10mm\" height=\"10mm\">\n<rect x=\"0\" y=\"0\" width=\"10\" height=\"10\" fill=\"#ffffff\"/>\n<image x=\"5\" y=\"0\" width=\"5\" height=\"5\" preserveAspectRatio=\"none\" href=\"data:image/png;base64,{logo}\"/>\n</svg>\n"
        );
        let out = resvg::tiny_skia::Pixmap::decode_png(&png(&svg, 4.0).unwrap()).unwrap();
        let at = |x: u32, y: u32| out.pixel(x, y).unwrap().demultiply();
        assert_eq!(
            (at(30, 10).red(), at(30, 10).green()),
            (255, 0),
            "inside the logo"
        );
        assert_eq!(
            (at(10, 30).red(), at(10, 30).green()),
            (255, 255),
            "outside it"
        );
    }
    use crate::project::ProjectKind;
    use crate::project::tests::{design_in, library_in, manifest};

    #[test]
    fn writes_keep_laid_out_blocks_current() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let mut s = Session::open(&board).unwrap();
        layout(&mut s, None, None, None, false, None, None).unwrap();
        let path = board.join("blocks/top/layout.json");
        let before = std::fs::read_to_string(&path).unwrap();
        let revs = crate::server::revisions(s.project());
        let layout_rev = revs["layout/top"].clone();
        assert!(layout_rev.is_string(), "{revs:?}");
        crate::partcmd::component_add(
            &mut s,
            "top",
            Some("r9"),
            &crate::partcmd::ComponentFields {
                of: Some("r_100k".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert_ne!(before, after);
        assert!(after.contains("\"r9\""), "{after}");
        // A viewer hears which block's layout moved.
        assert_ne!(
            crate::server::revisions(s.project())["layout/top"],
            layout_rev
        );
        // Connecting it draws it joined, in the same change.
        crate::partcmd::wire(
            &mut s,
            "top/r9/1",
            crate::partcmd::Wire::To {
                net: "sda",
                new: false,
            },
            None,
        )
        .unwrap();
        let p = s.project();
        let b = p.conn.block(&Id::parse("top", "b").unwrap()).unwrap();
        let laid = schem::lay(p, b, None, &[], Relayout::None).unwrap();
        assert!(laid.invalid.is_none() && !laid.stale, "{:?}", laid.invalid);
    }

    #[test]
    fn a_write_heals_a_broken_layout() {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        let mut s = Session::open(&board).unwrap();
        layout(&mut s, None, None, None, false, None, None).unwrap();
        let path = board.join("blocks/top/layout.json");
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let key = v["placed"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        v["placed"][&key]["at"][1] = serde_json::json!(190_000_000 - 2 * ryusch::geom::GRID);
        crate::source::write_atomic(&path, crate::canonical::to_string(&v)).unwrap();
        let mut s = Session::open(&board).unwrap();
        {
            let p = s.project();
            let b = p.conn.block(&Id::parse("top", "b").unwrap()).unwrap();
            let laid = schem::lay(p, b, None, &[], Relayout::None).unwrap();
            assert!(laid.invalid.is_some(), "the file is broken");
        }
        crate::partcmd::component_add(
            &mut s,
            "top",
            Some("r9"),
            &crate::partcmd::ComponentFields {
                of: Some("r_100k".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let p = s.project();
        let b = p.conn.block(&Id::parse("top", "b").unwrap()).unwrap();
        let laid = schem::lay(p, b, None, &[], Relayout::None).unwrap();
        assert!(
            laid.invalid.is_none(),
            "the write left it broken: {:?}",
            laid.invalid
        );
    }

    #[test]
    fn a_stacked_blocks_layers_draw_their_own_designators() {
        let (_dir, p) = crate::netlist::tests::project(&[]);
        let svg = |layer: Option<&str>| {
            let a = render(
                &p,
                None,
                Some("s"),
                None,
                layer,
                Format::Svg,
                None,
                false,
                Default::default(),
                &[],
                false,
                // The canvas alone: paper's title block names the layer.
                Some(false),
                &Default::default(),
            )
            .unwrap();
            (String::from_utf8(a.binary.unwrap()).unwrap(), a.result)
        };
        let (first, v) = svg(None);
        assert!(first.contains(">U1_A<"), "{first}");
        assert_eq!(v["layer"]["path"], "ch_a");
        assert_eq!(v["layers"].as_array().unwrap().len(), 2);
        let (second, v) = svg(Some("B"));
        assert!(second.contains(">U1_B<") && !second.contains(">U1_A<"));
        assert_eq!(v["layer"]["stack_path"], "B");
        // The drawing is the same but for the text and its measure.
        let plain = |svg: &str| -> String {
            svg.split("textLength=\"")
                .enumerate()
                .map(|(i, x)| {
                    if i == 0 {
                        x
                    } else {
                        x.split_once('"').map_or(x, |(_, r)| r)
                    }
                })
                .collect()
        };
        assert_eq!(plain(&first.replace("U1_A", "U1_B")), plain(&second));
        let e = render(
            &p,
            None,
            Some("s"),
            None,
            Some("C"),
            Format::Svg,
            None,
            false,
            Default::default(),
            &[],
            false,
            None,
            &Default::default(),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::NotFound);
        assert_eq!(e.details["layers"].as_array().unwrap().len(), 2);
        // The parent draws the two as one stack.
        let (top, _) = {
            let a = render(
                &p,
                None,
                Some("top"),
                None,
                None,
                Format::Svg,
                None,
                false,
                Default::default(),
                &[],
                false,
                None,
                &Default::default(),
            )
            .unwrap();
            (String::from_utf8(a.binary.unwrap()).unwrap(), a.result)
        };
        assert!(
            top.contains(">×2<") && top.contains(">ch_a, ch_b<"),
            "{top}"
        );
    }
}
