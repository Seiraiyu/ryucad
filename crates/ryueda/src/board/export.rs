//! `board export` (design 732): a board's fabrication package. Gerber X2
//! per layer and Excellon drills through `ryu-gerber`, the design's BOM
//! and pick and place (and both in the preset's assembly form), and
//! `manifest.json`: each file's name, function and BLAKE3, the board's,
//! design's and project's revisions, the DRC counts and ryueda's version.
//! Refused with `drc_failed` while the board has a DRC error, unless
//! `allow_errors`, which the manifest records. Each file's text is in the
//! answer; the CLI writes them into `--out`. Nothing exported is
//! committed.

use super::cmd;
use super::shapes::BoardShapes;
use super::{assembly, fab, occ, preset};
use crate::error::{Code, Error, Result};
use crate::pdm::bom::COLUMNS;
use crate::session::Session;
use rayon::prelude::*;
use ryu_gerber::Software;
use ryu_gerber::excellon::SlotForm;
use serde_json::{Value, json};
use std::borrow::Cow;

/// The manifest's file name in `--out`.
pub const MANIFEST: &str = "manifest.json";

/// The vendor in `.GenerationSoftware`.
pub const VENDOR: &str = "Seiraiyu";

/// How slots are written, settled against gerbv and JLC's stated format
/// (`docs/claude/ryueda-board.md`).
// Settled in plan 5.C (2026-11-17): gerbv 2.10.0 reads drilled slots
// (G85) without a warning and its raster matches, and refuses routed ones
// ("Unsupported G00 (rout mode)", M15, G01, M16). JLC's "How to generate
// Gerber and drill files in KiCad 9"
// (https://jlcpcb.com/help/article/how-to-generate-gerber-and-drill-files-in-kicad-9,
// read by the coxswain on 2026-11-17) says "Use alternate drill mode for
// oval holes": "Tick to generate accurate slots and oval holes", KiCad's
// G85 form; no JLC page mentions M15/M16.
pub const SLOTS: SlotForm = SlotForm::G85;

/// The manifest's name for [`SLOTS`].
pub fn slots_name() -> &'static str {
    match SLOTS {
        SlotForm::G85 => "g85",
        SlotForm::Routed => "routed",
    }
}

/// One file of the package: text, or bytes (a drawing's PDF).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub function: String,
    pub text: String,
    /// Set for a binary file, whose `text` is empty.
    pub bytes: Option<Vec<u8>>,
    /// A drawing's document ID and type.
    pub document: Option<(String, crate::board::document::DocType)>,
}

impl File {
    /// A text file.
    pub fn text(name: String, function: String, text: String) -> File {
        File {
            name,
            function,
            text,
            bytes: None,
            document: None,
        }
    }

    /// What the file holds.
    pub fn content(&self) -> &[u8] {
        self.bytes.as_deref().unwrap_or(self.text.as_bytes())
    }
}

/// Each file of a package answer and its content: `text`, or its slice
/// of `blob` when it has an `offset`.
pub fn contents<'a>(answer: &'a Value, blob: &'a [u8]) -> Vec<(&'a Value, Cow<'a, [u8]>)> {
    answer["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let c = match (f["offset"].as_u64(), f["bytes"].as_u64()) {
                (Some(o), Some(n)) => blob.get(o as usize..(o + n) as usize).unwrap_or_default(),
                _ => f["text"].as_str().unwrap_or_default().as_bytes(),
            };
            (f, Cow::Borrowed(c))
        })
        .collect()
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex()[..32].to_owned()
}

/// A writer's refusal as ryueda's: past the formats' range is
/// `board_out_of_range`; anything else is ryueda's bug (it never makes
/// what the writer refuses).
pub fn gerber_error(e: ryu_gerber::Error, file: &str) -> Error {
    match e {
        ryu_gerber::Error::OutOfRange(_) => {
            Error::new(Code::BoardOutOfRange, format!("{file}: {e}")).with("file", file)
        }
        other => Error::new(Code::Internal, format!("{file} can't be written: {other}"))
            .with("file", file),
    }
}

/// The Gerber layers and the drill files (each drill file only when it
/// has holes), the layers written in parallel and kept in order: `board`
/// is the board's ID, which its items' references hold, and `stem` what
/// the files are named for ([`super::file_stem`], #1169).
pub fn fabrication(board: &str, stem: &str, s: &BoardShapes, version: &str) -> Result<Vec<File>> {
    let sw = Software {
        vendor: VENDOR.into(),
        application: "ryueda".into(),
        version: version.into(),
    };
    let layers = fab::layers(board, s)?;
    let mut out: Vec<File> = layers
        .par_iter()
        .map(|lf| {
            let name = format!("{stem}-{}.{}", lf.function, lf.ext);
            let text =
                ryu_gerber::gerber::write(&lf.layer, &sw).map_err(|e| gerber_error(e, &name))?;
            Ok(File::text(name, lf.function.clone(), text))
        })
        .collect::<Result<_>>()?;
    for (function, d) in fab::drills(s) {
        if d.holes.is_empty() {
            continue;
        }
        let name = format!("{stem}-{function}.drl");
        let text =
            ryu_gerber::excellon::write(&d, &sw, SLOTS).map_err(|e| gerber_error(e, &name))?;
        out.push(File::text(name, function, text));
    }
    Ok(out)
}

/// What `board.export` is asked for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ask<'a> {
    pub allow_errors: bool,
    /// `gerber`, `ipc2581`; `gerber` alone when empty (ryueda 9.A).
    pub formats: &'a [String],
    /// The IPC-2581 file's time.
    pub time_stamp: Option<&'a str>,
    /// Leave the board's documents out (`--no-documents`).
    pub no_documents: bool,
}

/// The formats an export can write.
pub const FORMATS: [&str; 2] = ["gerber", "ipc2581"];

/// The IPC-2581 file's sender.
pub fn ipc_software(version: &str) -> ryu_ipc2581::Software {
    ryu_ipc2581::Software {
        vendor: VENDOR.into(),
        name: "ryueda".into(),
        version: version.into(),
    }
}

/// Seconds since 1970 in UTC as `xsd:dateTime`, `1970-01-01T00:00:00Z`
/// (civil from days, all integers).
pub fn utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// A time stamp as given, if it is exactly `YYYY-MM-DDTHH:MM:SSZ`.
pub fn given(t: &str) -> Result<String> {
    let b = t.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r.clone()].iter().all(u8::is_ascii_digit);
    let num = |r: std::ops::Range<usize>| t[r].parse::<u32>().unwrap_or(99);
    let ok = b.len() == 20
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'T'
        && digits(11..13)
        && b[13] == b':'
        && digits(14..16)
        && b[16] == b':'
        && digits(17..19)
        && b[19] == b'Z'
        && (1..=12).contains(&num(5..7))
        && (1..=31).contains(&num(8..10))
        && num(11..13) < 24
        && num(14..16) < 60
        && num(17..19) < 60;
    if !ok {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{t:?} isn't a time stamp: give YYYY-MM-DDTHH:MM:SSZ, in UTC"),
        )
        .with("param", "time_stamp"));
    }
    Ok(t.to_owned())
}

/// The IPC-2581 file's time: the one asked for; else, when the board
/// and the project are as HEAD has them, HEAD's commit time; else now
/// (design 1037, ryucad's rule for STEP).
pub fn file_time(session: &mut Session, id: &crate::id::Id, asked: Option<&str>) -> Result<String> {
    if let Some(t) = asked {
        return given(t);
    }
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    };
    let p = session.project();
    let mine = (
        p.revision.clone(),
        p.boards.get(id).map(|b| b.revision.clone()),
    );
    let Ok(repo) = ryu_git::repo::repo::<crate::Eda>(session.root()) else {
        return Ok(utc(now()));
    };
    let Some(head) = repo.head_commit() else {
        return Ok(utc(now()));
    };
    let committed = session
        .at(&head)
        .map(|(_, then)| {
            (
                then.revision.clone(),
                then.boards.get(id).map(|b| b.revision.clone()),
            ) == mine
        })
        .unwrap_or(false);
    if committed {
        return Ok(utc(repo.commit_time(&head)?));
    }
    Ok(utc(now()))
}

/// `board.export`: the package, every text file's text in the answer
/// and every binary file's bytes in the blob, at its `offset`.
pub fn package(
    session: &mut Session,
    board: &str,
    ask: &Ask,
    version: &str,
) -> Result<(Value, Vec<u8>)> {
    let allow_errors = ask.allow_errors;
    let formats: Vec<&str> = if ask.formats.is_empty() {
        vec!["gerber"]
    } else {
        let mut f: Vec<&str> = ask.formats.iter().map(String::as_str).collect();
        f.dedup();
        f
    };
    if let Some(bad) = formats.iter().find(|f| !FORMATS.contains(f)) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{bad:?} isn't a format: gerber or ipc2581"),
        )
        .with("param", "formats"));
    }
    let id = cmd::find(session.project(), board)?.id.clone();
    let time = if formats.contains(&"ipc2581") {
        Some(file_time(session, &id, ask.time_stamp)?)
    } else {
        None
    };
    cmd::refuse_unreadable(session.project(), &session.project().boards[&id])?;
    // From scratch, whatever the session keeps (#2170).
    let check = session.board_check_whole(&id)?;
    let errors = check.errors();
    let drc = json!({
        "errors": errors,
        "warnings": check.warnings(),
        "counts": check.by_code(),
        "incomplete": check.incomplete,
    });
    let mut drc = drc;
    if check.waived() > 0 {
        drc["waived"] = json!(check.waived());
    }
    if let Some(r) = check.import_rounding(&[], 0) {
        drc["import_rounding"] = r;
    }
    // #2769: what a refusal's `findings` leave out, and its counts don't.
    if !check.truncated.is_empty() {
        drc["truncated"] = json!(check.cut());
    }
    if errors > 0 && !allow_errors {
        return Err(Error::new(
            Code::DrcFailed,
            format!(
                "board {} ({id}) has {errors} DRC error(s): fix them (`ryueda board drc {id}` lists them) or export with --allow-errors",
                check.shapes.name
            ),
        )
        .with(
            "report",
            json!({"board": format!("board/{id}"), "findings": check.findings, "drc": drc}),
        ));
    }
    // ryueda 20.E: each of the board's documents as a PDF, built while
    // the session is still the caller's to borrow.
    let mut drawings: Vec<File> = Vec::new();
    if formats.contains(&"gerber") && !ask.no_documents {
        let ids: Vec<String> = session.project().boards[&id]
            .documents
            .keys()
            .map(ToString::to_string)
            .collect();
        for d in ids {
            let (_, did, doc, _, built) = super::document::cmd::built(session, id.as_str(), &d)
                .map_err(|e| e.with("document", d.as_str()))?;
            drawings.push(File {
                bytes: Some(super::document::output::pdf(&built, &doc.name)),
                document: Some((did.to_string(), doc.kind)),
                ..File::text(String::new(), "drawing".into(), String::new())
            });
        }
    }
    let session: &Session = session;
    let p = session.project();
    let b = &p.boards[&id];
    let file = cmd::board_of(b)?;
    let preset = preset::resolve(p, &file.preset).ok_or_else(|| {
        Error::new(
            Code::InvalidDocument,
            format!("preset {} isn't known", file.preset),
        )
    })?;
    let (n, occs) = occ::occurrences(p, &file.design)?;
    let stem = super::file_stem(&file.name, &id, &super::other_stems(p, &id));
    let lines = assembly::bom_lines(session, p, &n);
    let (rows, left_out) = assembly::rows(&occs, b);
    let mut files = Vec::new();
    let gerber = formats.contains(&"gerber");
    if gerber {
        files = fabrication(id.as_str(), &stem, &check.shapes, version)?;
        let config = ryupdm::config::Config::read_in(&*session.files(), crate::pdm::NAME)?;
        files.push(File::text(
            format!("{stem}-bom.csv"),
            "bom".into(),
            ryupdm::lines::csv(&lines, &config, &COLUMNS),
        ));
        files.push(File::text(
            format!("{stem}-pos.csv"),
            "pick-and-place".into(),
            assembly::pos_csv(&rows),
        ));
    }
    if let Some(form) = preset.assembly.as_ref().filter(|_| gerber) {
        files.push(File::text(
            format!("{stem}-bom-{}.csv", form.name),
            format!("bom-{}", form.name),
            assembly::bom_form(&lines, form),
        ));
        files.push(File::text(
            format!("{stem}-pos-{}.csv", form.name),
            format!("pick-and-place-{}", form.name),
            assembly::pos_form(&rows, form),
        ));
    }
    for mut f in drawings {
        f.name = format!("{stem}-{}.pdf", f.document.as_ref().expect("a drawing").0);
        files.push(f);
    }
    if let Some(time) = &time {
        // ryueda 16.B: capped vias, by tenting or in a filled pad (16.A's).
        let capped: std::collections::BTreeSet<String> = check
            .shapes
            .vias
            .iter()
            .filter(|v| v.mask == super::rules::ViaMask::Filled)
            .map(|v| v.id.to_string())
            .chain(
                super::drc::via_in_pad_recorded(&check.conn, &check.shapes, &check.rules)
                    .into_iter()
                    .filter(|(_, _, f)| *f == "filled_capped")
                    .filter_map(|(v, _, _)| v.rsplit_once("via/").map(|(_, id)| id.to_owned())),
            )
            .collect();
        let board = super::ipc::board(
            id.as_str(),
            &file.name,
            file,
            &p.presets,
            b,
            &check.shapes,
            &occs,
            &lines,
            time,
            &capped,
        )?;
        let name = format!("{stem}.ipc2581.xml");
        let text = ryu_ipc2581::write(&board, &ipc_software(version)).map_err(|e| {
            Error::new(Code::Internal, format!("{name} can't be written: {e}")).with("file", &name)
        })?;
        files.push(File::text(name, "ipc2581".into(), text));
    }
    // ryueda 8.A: a copper file of an empty layer says so, only then.
    let empty: std::collections::BTreeSet<String> =
        super::drc::empty_layers(&check.conn, id.as_str(), check.incomplete)
            .iter()
            .filter_map(|f| f.details["layer"].as_str().map(|l| format!("copper-{l}")))
            .collect();
    let listed = |f: &File| {
        let mut v = json!({"name": f.name, "function": f.function, "blake3": hash(f.content()), "bytes": f.content().len()});
        if empty.contains(&f.function) {
            v["empty"] = json!(true);
        }
        if let Some((d, kind)) = &f.document {
            v["document"] = json!(d);
            v["type"] = serde_json::to_value(kind).expect("serialises");
        }
        v
    };
    let mut manifest = json!({
        "schema": 1,
        "board": format!("board/{id}"),
        "board_revision": b.revision,
        "design": format!("design/{}", file.design),
        "design_netlist": hash(crate::canonical::to_string(&n.to_json()).as_bytes()),
        "project_revision": p.revision,
        "preset": preset.name,
        "slots": slots_name(),
        "drc": drc,
        "allow_errors": allow_errors,
        "left_out": left_out,
        "files": files.iter().map(listed).collect::<Vec<_>>(),
        "ryueda": version,
    });
    if formats != ["gerber"] {
        manifest["formats"] = json!(formats);
    }
    if let Some(st) = &file.stackup {
        manifest["copper_layers"] = json!(st.copper());
        manifest["stackup"] = json!(st);
    }
    // ryueda 7.B: the waivers the package was released under, only when
    // the board has any.
    if let Some(r) = b.rules.as_ref().and_then(|l| l.item.as_ref().ok())
        && !r.waivers.is_empty()
    {
        manifest["waivers"] = json!(
            r.waivers
                .iter()
                .map(|(id, w)| {
                    let mut v = serde_json::to_value(w).expect("serialises");
                    v["id"] = json!(id);
                    v
                })
                .collect::<Vec<_>>()
        );
    }
    // ryueda 16.A: vias the rules let into SMD pads, and how they are
    // filled, so the fabricator is told; only when there are any.
    if let Some(v) = vias_in_pad(&check.conn, &check.shapes, &check.rules) {
        manifest["vias_in_pad"] = v;
    }
    // ryueda 16.B: plugged and filled vias, so the fabricator is told;
    // only when there are any.
    if let Some(v) = via_masks(&check.shapes, id.as_str()) {
        manifest["via_mask"] = v;
    }
    files.push(File::text(
        MANIFEST.to_owned(),
        "manifest".into(),
        crate::canonical::to_string(&manifest),
    ));
    let mut blob = Vec::new();
    let mut offsets = std::collections::BTreeMap::new();
    for f in files.iter().filter(|f| f.bytes.is_some()) {
        offsets.insert(f.name.clone(), blob.len());
        blob.extend_from_slice(f.content());
    }
    let answered: Vec<Value> = files
        .iter()
        .map(|f| {
            let mut v = listed(f);
            match offsets.get(&f.name) {
                Some(o) => v["offset"] = json!(o),
                None => v["text"] = json!(f.text),
            }
            v
        })
        .collect();
    let mut v = json!({
        "board": format!("board/{id}"),
        "revision": b.revision,
        "files": answered,
        "left_out": left_out,
        "drc": drc,
        "allow_errors": allow_errors,
    });
    // #2214: rules that may not have been applied to these files, said
    // even where the finding is waived.
    let mut warnings: Vec<Value> = super::rules::unreliable(&check.rules.file)
        .iter()
        .map(|u| json!({"code": Code::RuleScopeUnreliable, "message": u.message(), "rule": u.rule, "settings": u.names(), "scopes": u.scopes}))
        .collect();
    // #2786: an assembled board can't be ordered from this BOM.
    warnings.extend(crate::pdm::bom::export_warning(&lines));
    if !warnings.is_empty() {
        v["warnings"] = json!(warnings);
    }
    // ryueda 20.A (#999): how the form wrote bottom parts' rotations, and
    // when that was checked, only for boards with parts on the bottom.
    if let Some(form) = preset.assembly.as_ref().filter(|_| gerber)
        && rows.iter().any(|r| r.bottom)
    {
        v["assembly"] = json!({
            "form": form.name,
            "bottom_rotation": form.bottom_rotation,
            "verified": preset::bottom_verified(&form.name),
        });
    }
    // ryueda 23.F (#1608): the footprints whose correction for the form
    // its pick and place file added, each with its parts.
    if let Some(form) = preset.assembly.as_ref().filter(|_| gerber) {
        let mut corrected: std::collections::BTreeMap<(&str, i64), Vec<&str>> =
            std::collections::BTreeMap::new();
        for r in &rows {
            if let Some(c) = r.corrections.get(form.name.as_ref()) {
                corrected
                    .entry((r.footprint.as_str(), *c))
                    .or_default()
                    .push(r.designator.as_str());
            }
        }
        if !corrected.is_empty() {
            v["assembly"]["form"] = json!(form.name);
            v["assembly"]["corrected"] = corrected
                .into_iter()
                .map(|((footprint, c), parts)| {
                    json!({"footprint": footprint, "rotation_mdeg": c, "parts": parts})
                })
                .collect();
        }
    }
    Ok((v, blob))
}

/// The manifest's `vias_in_pad`: each via the rules let wholly into a
/// surface pad of its net, the pad and its fill (ryueda 16.A); `None`
/// when there are none, so a board without them keeps its bytes.
fn vias_in_pad(
    c: &super::connect::Connectivity,
    s: &super::shapes::BoardShapes,
    rules: &super::rules::Rules,
) -> Option<Value> {
    let vip = super::drc::via_in_pad_recorded(c, s, rules);
    (!vip.is_empty()).then(|| {
        json!(
            vip.iter()
                .map(|(v, p, f)| json!({"via": v, "pad": p, "fill": f}))
                .collect::<Vec<_>>()
        )
    })
}

/// The manifest's `via_mask`: each plugged or filled via (ryueda 16.B);
/// `None` when there are none, so a board without them keeps its bytes.
fn via_masks(s: &BoardShapes, board: &str) -> Option<Value> {
    use super::rules::ViaMask;
    let v: Vec<Value> = s
        .vias
        .iter()
        .filter(|v| matches!(v.mask, ViaMask::Plugged | ViaMask::Filled))
        .map(|v| json!({"via": format!("{board}:via/{}", v.id), "mask": v.mask.name()}))
        .collect();
    (!v.is_empty()).then(|| json!(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2170: an export judges the board from scratch, so a kept check
    /// that lost an error can't let it through; the session then keeps
    /// the fresh one, and a state built whole is used as it is.
    #[test]
    fn an_export_never_trusts_an_edited_check() {
        let (_dir, mut s) = crate::board::document::cmd::tests::session_with_board();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let gerber = ["gerber".to_owned()];
        let ask = Ask {
            allow_errors: false,
            formats: &gerber,
            time_stamp: None,
            no_documents: true,
        };
        let errors = s.board_check(&b).unwrap().errors();
        assert!(errors > 0, "the fixture's board has errors");
        s.lives[0].2.lose_findings();
        assert_eq!(
            s.board_check(&b).unwrap().errors(),
            0,
            "the kept check is stale"
        );
        let e = package(&mut s, "b", &ask, "0.0.0").unwrap_err();
        assert_eq!(e.code, Code::DrcFailed);
        let now = s.board_check(&b).unwrap();
        assert_eq!(now.errors(), errors, "the session keeps the fresh check");
        // Built whole, it is what the next export reads.
        package(&mut s, "b", &ask, "0.0.0").unwrap_err();
        assert!(std::sync::Arc::ptr_eq(&now, &s.board_check(&b).unwrap()));
    }

    #[test]
    fn an_export_writes_each_documents_pdf_unless_asked_not_to() {
        let (_dir, mut s) = crate::board::document::cmd::tests::session_with_board();
        let gerber = ["gerber".to_owned()];
        let ask = |no_documents| Ask {
            allow_errors: true,
            formats: &gerber,
            time_stamp: None,
            no_documents,
        };
        let (before, blob) = package(&mut s, "b", &ask(false), "0.0.0").unwrap();
        assert!(blob.is_empty(), "no documents, no bytes");
        crate::board::document::cmd::create(
            &mut s,
            "b",
            &crate::board::document::cmd::CreateAsk {
                kind: "fabrication",
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let (v, blob) = package(&mut s, "b", &ask(false), "0.0.0").unwrap();
        let pdf = v["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["function"] == "drawing")
            .unwrap();
        assert!(pdf["name"].as_str().unwrap().ends_with("-fab.pdf"), "{pdf}");
        assert_eq!(pdf["type"], "fabrication");
        assert_eq!(pdf["document"], "fab");
        assert!(pdf.get("text").is_none(), "{pdf}");
        let o = pdf["offset"].as_u64().unwrap() as usize;
        assert_eq!(&blob[o..o + 4], b"%PDF");
        assert_eq!(blob.len() as u64, pdf["bytes"].as_u64().unwrap());
        // The manifest lists it with its hash, by its bytes.
        let manifest = v["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["function"] == "manifest")
            .unwrap();
        let m: Value = serde_json::from_str(manifest["text"].as_str().unwrap()).unwrap();
        let listed = m["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["function"] == "drawing")
            .unwrap();
        assert_eq!(listed["blake3"], json!(hash(&blob)));
        // --no-documents is the package without them, file for file.
        let (none, blob) = package(&mut s, "b", &ask(true), "0.0.0").unwrap();
        assert!(blob.is_empty());
        let names = |v: &Value| -> Vec<String> {
            v["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["name"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(names(&none), names(&before));
    }

    #[test]
    fn a_binary_file_is_hashed_by_its_bytes_and_answered_by_its_offset() {
        let f = File {
            bytes: Some(vec![0x25, 0x50, 0x44, 0x46, 0xff]),
            ..File::text("b-fab.pdf".into(), "drawing".into(), String::new())
        };
        assert_eq!(f.content(), b"%PDF\xff");
        let answer = json!({"files": [
            {"name": "b-bom.csv", "text": "a,b\n"},
            {"name": "b-fab.pdf", "offset": 0, "bytes": 5},
        ]});
        let blob = f.content().to_vec();
        let got: Vec<(String, Vec<u8>)> = contents(&answer, &blob)
            .into_iter()
            .map(|(v, c)| (v["name"].as_str().unwrap().to_owned(), c.into_owned()))
            .collect();
        assert_eq!(
            got,
            [
                ("b-bom.csv".to_owned(), b"a,b\n".to_vec()),
                ("b-fab.pdf".to_owned(), b"%PDF\xff".to_vec())
            ]
        );
    }

    #[test]
    fn a_manifest_lists_filled_vias_in_pads_only_when_there_are_any() {
        use crate::board::testing::{MM, UM, board};
        use crate::board::{connect, preset, rules::Rules};
        // Task 16's exposed pad with a via wholly in it, on jlc-4l.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "9", (5 * MM, 5 * MM), (2 * MM, 2 * MM), Some("gnd"));
        let plain = connect::connect("b", &s);
        let rules = Rules::plain(&preset::JLC_4L);
        assert_eq!(vias_in_pad(&plain, &s, &rules), None);
        s.via("ep", "gnd", (5 * MM, 5 * MM), 300 * UM, 600 * UM);
        let c = connect::connect("b", &s);
        assert_eq!(
            vias_in_pad(&c, &s, &rules),
            Some(json!([{"via": "b:via/ep", "pad": "b:u1/9", "fill": "filled_capped"}]))
        );
        // Where the rules forbid it, it is DRC's, not the manifest's.
        assert_eq!(vias_in_pad(&c, &s, &Rules::plain(&preset::JLC_2L)), None);
    }

    #[test]
    fn a_manifest_lists_plugged_and_filled_vias_only_when_there_are_any() {
        use crate::board::rules::ViaMask;
        let mut s = crate::board::testing::board(20_000_000, 10_000_000);
        s.via("v1", "a", (5_000_000, 5_000_000), 300_000, 600_000)
            .via("v2", "a", (9_000_000, 5_000_000), 300_000, 600_000)
            .via("v3", "a", (13_000_000, 5_000_000), 300_000, 600_000);
        assert_eq!(via_masks(&s, "b"), None);
        s.vias[0].mask = ViaMask::Plugged;
        s.vias[1].mask = ViaMask::Filled;
        s.vias[2].mask = ViaMask::Untented;
        assert_eq!(
            via_masks(&s, "b"),
            Some(
                json!([{"via": "b:via/v1", "mask": "plugged"}, {"via": "b:via/v2", "mask": "filled"}])
            )
        );
    }

    #[test]
    fn utc_is_a_date_and_time_to_the_second() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc(1_795_910_400), "2026-11-29T00:00:00Z");
        assert_eq!(utc(1_795_910_400 - 1), "2026-11-28T23:59:59Z");
        assert_eq!(utc(-1), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn a_given_time_stamp_is_checked_and_kept() {
        assert_eq!(
            given("2026-11-30T12:00:00Z").unwrap(),
            "2026-11-30T12:00:00Z"
        );
        for bad in [
            "2026-11-30",
            "2026-11-30T12:00:00",
            "2026-13-30T12:00:00Z",
            "2026-11-30T24:00:00Z",
            "2026-11-30 12:00:00Z",
            "２026-11-30T12:00:00Z",
        ] {
            assert_eq!(given(bad).unwrap_err().code, Code::InvalidParam, "{bad}");
        }
    }

    #[test]
    fn fabrication_files_are_named_for_the_board_and_read_back() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let s = crate::board::shapes::build(&p, &p.boards[&id]).unwrap();
        let files = fabrication("b", "b", &s, "9.9.9").unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            &names[..9],
            [
                "b-copper-top.gtl",
                "b-copper-bottom.gbl",
                "b-mask-top.gts",
                "b-mask-bottom.gbs",
                "b-paste-top.gtp",
                "b-paste-bottom.gbp",
                "b-silk-top.gto",
                "b-silk-bottom.gbo",
                "b-profile.gm1",
            ]
        );
        for f in &files[..9] {
            let img =
                ryu_gerber::read::gerber(&f.text).unwrap_or_else(|e| panic!("{}: {e}", f.name));
            assert_eq!(img.attrs[".GenerationSoftware"], "Seiraiyu,ryueda,9.9.9");
        }
        let top = ryu_gerber::read::gerber(&files[0].text).unwrap();
        let pads = top
            .objects
            .iter()
            .filter(|o| o.attrs.contains_key(".P"))
            .count();
        assert_eq!(pads, s.pads.iter().filter(|p| p.top).count());
        for f in files.iter().filter(|f| f.name.ends_with(".drl")) {
            ryu_gerber::read::excellon(&f.text).unwrap_or_else(|e| panic!("{}: {e}", f.name));
        }
        // The same board, the same bytes, on one thread and eight.
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| {
                    fabrication("b", "b", &s, "9.9.9")
                        .unwrap()
                        .into_iter()
                        .map(|f| f.text)
                        .collect::<Vec<_>>()
                })
        };
        assert_eq!(run(1), run(8));
    }

    #[test]
    fn past_the_formats_range_is_board_out_of_range() {
        let e = gerber_error(
            ryu_gerber::Error::OutOfRange(ryu_board::geom::Point::new(1 << 40, 0)),
            "b-copper-top.gtl",
        );
        assert_eq!(e.code, Code::BoardOutOfRange);
        assert_eq!(
            gerber_error(ryu_gerber::Error::Holes, "x").code,
            Code::Internal
        );
    }
}
