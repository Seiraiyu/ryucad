//! How connectivity is written. A request works out the files it would
//! change; the project is read again over them in memory, and the write
//! goes to disk only if that adds no error to any file (by code, path and
//! pointer): a pin naming a net that isn't there, a duplicate name, a
//! cycle. Electrical judgement is ERC's, never a write's.

use crate::conn::{self, NC, Node};
use crate::design::BlockFiles;
use crate::doc;
use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::id::Id;
use crate::project::{Project, resolve};
use crate::session::{Session, path_of};
use crate::source::write_atomic;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The files a write changes: each path's new text, or `None` to delete
/// it.
#[derive(Clone, Default, Debug)]
pub struct Writes(pub Vec<(String, Option<String>)>);

impl Writes {
    /// Writes `t` as a `kind` at `path`.
    pub fn put<T: Serialize>(&mut self, path: String, t: &T, kind: &str) {
        let v = serde_json::to_value(t).expect("file types serialize");
        let format = conn::format_of(kind, &v);
        self.0.push((path, Some(doc::to_string(&v, kind, format))));
    }

    pub fn delete(&mut self, path: String) {
        self.0.push((path, None));
    }

    /// The paths written or deleted, in order.
    pub fn paths(&self) -> Vec<&str> {
        self.0.iter().map(|(p, _)| p.as_str()).collect()
    }
}

/// The errors in `after` that `before` doesn't have, by code, file and
/// place.
pub fn added_errors(before: &[Fault], after: &[Fault]) -> Vec<Fault> {
    let key = |f: &Fault| {
        (
            f.error.code,
            f.error.details.get("path").cloned(),
            f.error.details.get("pointer").cloned(),
        )
    };
    after
        .iter()
        .filter(|f| f.is_error() && !before.iter().any(|b| key(b) == key(f)))
        .cloned()
        .collect()
}

/// The refusal of a write that would add `errors`: the first's code, with
/// every one in the details.
pub fn refused(what: &str, errors: &[Fault]) -> Error {
    let first = &errors[0].error;
    Error::new(
        first.code,
        format!(
            "{what} would leave {} fault(s): {}",
            errors.len(),
            first.message
        ),
    )
    .with("faults", fault::list(errors))
}

/// The project as it would be after `writes`, read from the session's
/// files with them applied.
pub fn proposed(session: &Session, writes: &Writes) -> Result<Project> {
    proposed_with(session, writes, &[])
}

/// [`proposed`] with `blobs` (files of bytes, STEP models) in place
/// before the writes.
pub fn proposed_with(
    session: &Session,
    writes: &Writes,
    blobs: &[(String, Arc<[u8]>)],
) -> Result<Project> {
    // The changes over the session's files, the last of a path winning:
    // read through, never copied (ryueda 21.B, #1126).
    let mut over: BTreeMap<String, Option<Arc<[u8]>>> = BTreeMap::new();
    // A dry run's earlier writes first (ryueda 15.A: every request is
    // staged dry, so `comment apply`'s close follows its rule's write in
    // one dry run, and must build on it).
    for (path, bytes) in session.dry_writes() {
        over.insert(path.clone(), bytes.clone());
    }
    for (path, bytes) in blobs {
        over.insert(path.clone(), Some(bytes.clone()));
    }
    for (path, text) in &writes.0 {
        over.insert(path.clone(), text.as_ref().map(|t| Arc::from(t.as_bytes())));
    }
    let files = session.files();
    let src = crate::source::Overlay {
        base: &files,
        over: &over,
    };
    // Carried from the session's project, which is what `src` holds
    // without this write's own paths: the files', or a dry run's previewed
    // project, whose writes are laid under `over` above (ryueda 15.A, where
    // every request is a dry run until kept).
    let written: Vec<&str> = blobs
        .iter()
        .map(|(p, _)| p.as_str())
        .chain(writes.0.iter().map(|(p, _)| p.as_str()))
        .collect();
    if let Some(p) = session.project().with_board_writes(&src, &written)? {
        return Ok(p);
    }
    // A write of the manifest (a library added or pinned) resolves the
    // aliases it names.
    let manifest = writes
        .0
        .iter()
        .find(|(p, t)| p == crate::project::MANIFEST && t.is_some())
        .and_then(|(_, t)| crate::project::Manifest::read(t.as_deref()?.as_bytes()).ok());
    let manifest = manifest.as_ref().unwrap_or(&session.project().manifest);
    let aliases = resolve(session.root(), manifest);
    let p = Project::load_from(session.root(), &src, &aliases, &*session.pins)?;
    p.carry_levels(session.project(), &written);
    Ok(p)
}

/// Puts `writes` on disk if they add no error to the project, and takes
/// them in; refused with the first new fault's code otherwise.
pub fn commit(session: &mut Session, what: &str, writes: Writes) -> Result<()> {
    commit_with(session, what, writes, Vec::new())
}

/// [`commit`] with `blobs`, files of bytes (a design import's STEP
/// models), judged with the writes and written before them, in the same
/// logged change.
pub fn commit_with(
    session: &mut Session,
    what: &str,
    writes: Writes,
    blobs: Vec<(String, Arc<[u8]>)>,
) -> Result<()> {
    commit_judged(session, what, writes, blobs, true).map(drop)
}

/// [`commit`] of a write its caller has judged already (a library
/// object, by its own checks, ryueda 7.F): what it does to other files
/// (a symbol's new pin reported against the components using it) is
/// reported there, never refused. Dry, kept and logged as any write.
pub fn commit_own(session: &mut Session, what: &str, writes: Writes) -> Result<()> {
    commit_judged(session, what, writes, Vec::new(), false).map(drop)
}

/// [`commit_own`] with `blobs` (files of bytes, as [`commit_with`]'s): a
/// library import, judged by its own gate (#1807).
pub fn commit_own_with(
    session: &mut Session,
    what: &str,
    writes: Writes,
    blobs: Vec<(String, Arc<[u8]>)>,
) -> Result<()> {
    commit_judged(session, what, writes, blobs, false).map(drop)
}

/// [`commit`], answering the blocks it laid out again in the same change
/// (their drawings changed: ryueda 18.D's rule writes), by ID.
pub fn commit_laying(session: &mut Session, what: &str, writes: Writes) -> Result<Vec<String>> {
    let laid = commit_judged(session, what, writes, Vec::new(), true)?;
    Ok(laid
        .iter()
        .filter_map(|p| {
            p.strip_prefix(&format!("{}/", crate::conn::BLOCKS))?
                .split('/')
                .next()
                .map(str::to_owned)
        })
        .collect())
}

/// The board files whose `outlined_texts` isn't what their drawings are
/// after `writes`, set right (#2331). Where a drawing that can't be read may
/// hold one, the mark stays as it was `before`, whatever a write that plans
/// the whole file (an import's) says of it (#2814).
fn outline_marks(before: &Project, after: &Project, writes: &Writes) -> Writes {
    use crate::board::file as bf;
    let touched: std::collections::BTreeSet<&str> = (writes.0.iter())
        .filter_map(|(p, _)| {
            let (id, rest) = p
                .strip_prefix(bf::BOARDS)?
                .strip_prefix('/')?
                .split_once('/')?;
            (rest == bf::BOARD_FILE || rest.starts_with(bf::DRAWINGS)).then_some(id)
        })
        .collect();
    let mut out = Writes::default();
    for id in touched {
        let Some(b) = Id::parse(id, "board")
            .ok()
            .and_then(|id| after.boards.get(&id))
        else {
            continue;
        };
        let Ok(file) = &b.board.item else { continue };
        let was = || {
            let b = before.boards.get(&b.id)?;
            Some(b.board.item.as_ref().ok()?.outlined_texts)
        };
        let outlined = (b.outlined().or_else(was)).unwrap_or(file.outlined_texts);
        if file.outlined_texts != outlined {
            let file = bf::Board {
                outlined_texts: outlined,
                ..file.clone()
            };
            out.put(bf::board_path(&b.id), &file, bf::BOARD_KIND);
        }
    }
    out
}

/// The project as it would be after `writes` and `blobs`, the boards' own
/// marks of an outlined text (#2331) added to `writes`.
pub(crate) fn marked(
    session: &Session,
    writes: &mut Writes,
    blobs: &[(String, Arc<[u8]>)],
) -> Result<Project> {
    let after = proposed_with(session, writes, blobs)?;
    let marks = outline_marks(session.project(), &after, writes);
    if marks.0.is_empty() {
        return Ok(after);
    }
    writes.0.extend(marks.0);
    proposed_with(session, writes, blobs)
}

fn commit_judged(
    session: &mut Session,
    what: &str,
    mut writes: Writes,
    mut blobs: Vec<(String, Arc<[u8]>)>,
    judge: bool,
) -> Result<Vec<String>> {
    blobs.sort_by(|a, b| a.0.cmp(&b.0));
    let t = std::time::Instant::now();
    let mut after = {
        let _s = crate::profile::stage("proposed");
        marked(session, &mut writes, &blobs)?
    };
    // Blocks laid out whose drawing this changes are laid out again, in
    // the same change, so no agent meets a stale sheet.
    let keeping = crate::profile::stage("keep_current");
    // A block whose layout the write holds isn't laid out again (an
    // import's every sheet: 614 s of lpddr4-test-board's 797, ryueda 11.B).
    let written: std::collections::BTreeSet<&str> =
        writes.0.iter().map(|(p, _)| p.as_str()).collect();
    let current: Vec<(String, Option<String>)> =
        crate::schemcmd::keep_current(session.project(), &after, &written);
    drop(keeping);
    let laid: Vec<String> = current.iter().map(|(p, _)| p.clone()).collect();
    if !current.is_empty() {
        writes.0.extend(current);
        let _s = crate::profile::stage("proposed");
        after = proposed_with(session, &writes, &blobs)?;
    }
    let judging = crate::profile::stage("faults");
    if judge {
        let added = after.added_errors_since(session.project());
        if !added.is_empty() {
            return Err(refused(what, &added));
        }
    }
    drop(judging);
    session.phase("write.prepare", t.elapsed());
    // A dry run (ryueda 8.A): judged as a real write, then taken as the
    // session's project without touching disk; the server restores it.
    // Model files ride along as bytes (ryueda 15.A).
    if session.is_dry() {
        let written: Vec<String> = blobs
            .iter()
            .map(|(p, _)| p.clone())
            .chain(writes.paths().into_iter().map(str::to_owned))
            .collect();
        let bytes: Vec<(String, Option<Arc<[u8]>>)> = blobs
            .into_iter()
            .map(|(p, b)| (p, Some(b)))
            .chain(
                writes
                    .0
                    .into_iter()
                    .map(|(p, t)| (p, t.map(|t| Arc::from(t.into_bytes().into_boxed_slice())))),
            )
            .collect();
        session.preview(after, &written, bytes);
        return Ok(laid);
    }
    let t = std::time::Instant::now();
    let root = session.root().to_path_buf();
    let written: Vec<String> = blobs
        .iter()
        .map(|(p, _)| p.clone())
        .chain(writes.paths().into_iter().map(str::to_owned))
        .collect();
    let writing = crate::profile::stage("write_files");
    crate::source::plan_writes(written.iter().map(|p| path_of(&root, p)));
    // A path's last write is the one made, a text's over a blob's.
    let all = (blobs.into_iter().map(|(p, b)| (p, Some(Bytes::Blob(b)))))
        .chain(writes.0.into_iter().map(|(p, t)| (p, t.map(Bytes::Text))));
    put_files(&root, ordered(all))?;
    drop(writing);
    session.phase("write.files", t.elapsed());
    let t = std::time::Instant::now();
    // The project just judged is the project on disk now.
    let adopted = {
        let _s = crate::profile::stage("adopt");
        session.adopt(after, &written)
    };
    session.phase("write.adopt", t.elapsed());
    adopted.map(|_| laid)
}

/// What a write puts in a file: a document's text, or a model's or
/// image's bytes.
enum Bytes {
    Text(String),
    Blob(Arc<[u8]>),
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            Bytes::Text(t) => t.as_bytes(),
            Bytes::Blob(b) => b,
        }
    }
}

/// From how many files on a write's are put down together (a design
/// import's thousands), not one after another.
const TOGETHER: usize = 256;

/// Puts `writes`, as [`ordered`] gives them, on disk (`None` deletes).
///
/// Many at once are written side by side, each step of the order done
/// before the next begins: a write cut short leaves no file that lists
/// others, nor an import's record, before all it speaks of. Where each
/// file's write would wait on the disk, a step's wait together
/// ([`crate::source::write_batch`], #2933: BeagleBone's 96,093 files took
/// 103 s one wait each); under a daemon, which syncs behind, none waits.
/// Either way a file somebody saves meanwhile is kept (#2747), and the
/// first error by path of the first step that fails is the one given.
fn put_files<B: AsRef<[u8]> + Sync>(root: &Path, writes: Vec<(String, Option<B>)>) -> Result<()> {
    use rayon::prelude::*;
    let put = |(path, bytes): &(String, Option<B>)| -> Result<()> {
        let at = path_of(root, path);
        match bytes {
            Some(b) => write_atomic(&at, b),
            None if at.exists() => crate::activity::remove_file(root, &at),
            None => Ok(()),
        }
    };
    if writes.len() < TOGETHER {
        return writes.iter().try_for_each(put);
    }
    for step in writes.chunk_by(|a, b| rank(a) == rank(b)) {
        if step[0].1.is_none() || crate::source::defers_syncs() {
            let done: Vec<Result<()>> = step.par_iter().map(put).collect();
            done.into_iter().collect::<Result<()>>()?;
        } else {
            let files: Vec<(std::path::PathBuf, &[u8])> = step
                .iter()
                .filter_map(|(p, b)| Some((path_of(root, p), b.as_ref()?.as_ref())))
                .collect();
            crate::source::write_batch(&files)?;
        }
    }
    Ok(())
}

/// The step a file is written in (ryueda 15.B): content files; the files
/// that list them (`activity::is_index`), and designs and presets, whose
/// being there refuses an import its IDs; the root's and an import's
/// record (#2933); then deletions, the files that list others last.
fn rank<B>((p, b): &(String, Option<B>)) -> u8 {
    let dir = p.split_once('/').map(|(d, _)| d);
    let claims = [conn::DESIGNS, crate::board::preset::PRESETS];
    let index = crate::activity::is_index(p);
    let last = dir.is_none_or(|d| d == crate::import::record::IMPORTS);
    let second = index || (b.is_some() && dir.is_some_and(|d| claims.contains(&d)));
    match (b.is_some(), second, last) {
        (true, _, true) => 2,
        (true, false, false) => 0,
        (true, true, false) => 1,
        (false, false, _) => 3,
        (false, true, _) => 4,
    }
}

/// `writes` in the order they are put on disk (ryueda 15.B): each path's
/// last write, by [`rank`], each step by path. A crash part way leaves
/// complete files: at worst content no index lists yet, which `doctor`
/// reports and the write again finishes.
pub(crate) fn ordered<B>(
    writes: impl IntoIterator<Item = (String, Option<B>)>,
) -> Vec<(String, Option<B>)> {
    let last: BTreeMap<String, Option<B>> = writes.into_iter().collect();
    let mut v: Vec<_> = last.into_iter().collect();
    v.sort_by_key(rank);
    v
}

/// Makes the session's dry run real (ryueda 8.A): the writes it judged
/// put on disk, its proposed project and its checked boards kept, so the
/// write is neither judged nor checked twice. Nothing when no dry write
/// was previewed.
pub fn keep(session: &mut Session) -> Result<()> {
    let Some(writes) = session.keep_dry() else {
        return Ok(());
    };
    let t = std::time::Instant::now();
    let root = session.root().to_path_buf();
    let written: Vec<String> = writes.iter().map(|(p, _)| p.clone()).collect();
    let writing = crate::profile::stage("write_files");
    crate::source::plan_writes(written.iter().map(|p| path_of(&root, p)));
    let put = put_files(&root, ordered(writes));
    drop(writing);
    if let Err(e) = put {
        // Part way (ryueda 15.B): the session takes in what is on disk, so
        // the log sees the files that did change and undo takes them back;
        // the failure is the answer. A file somebody saved meanwhile
        // (#2747) is the server's to take in, once it has taken this back.
        if ryu_doc::source::changed_under(&root).is_none() {
            let _ = session.reread();
        }
        return Err(e);
    }
    session.phase("write.files", t.elapsed());
    let t = std::time::Instant::now();
    let adopted = {
        let _s = crate::profile::stage("adopt");
        session.adopt_kept(&written)
    };
    session.phase("write.adopt", t.elapsed());
    adopted
}

/// A block a request names, or `not_found`.
pub fn block<'a>(p: &'a Project, text: &str) -> Result<&'a BlockFiles> {
    let id = Id::parse(text, "block")?;
    p.conn.block(&id)
}

/// A block and an object in it, from `<block>/<id>`.
///
/// A component or a net in any form ryueda prints is read first
/// ([`crate::refs::any`], ryueda 15.D): `pico:c17`, `<board>:C17`, `C17`,
/// a net's ID in another case.
pub fn in_block<'a>(p: &'a Project, text: &str, what: &str) -> Result<(&'a BlockFiles, Id)> {
    let read;
    let text = match what {
        "component" => match crate::refs::any(p, text, crate::refs::Want::Component) {
            Ok(c) => {
                read = c;
                read.as_str()
            }
            // Not a reference path: `any`'s refusal names the forms.
            Err(e) if !text.contains('/') => return Err(e),
            Err(_) => text,
        },
        "net" => match crate::refs::any(p, text, crate::refs::Want::Net) {
            Ok(c) if !c.starts_with("rail:") && !c.contains("/rail:") => {
                read = c;
                read.as_str()
            }
            _ => text,
        },
        _ => text,
    };
    let Some((b, id)) = text.split_once('/') else {
        return Err(Error::new(
            Code::InvalidParam,
            format!("name a {what} as <block>/<{what}>"),
        )
        .with("reference", text));
    };
    let block = block(p, b)?;
    if what == "component" {
        return Ok((block, component_in(block, id)?));
    }
    Ok((block, Id::parse(id, what)?))
}

/// A component of `block` by its ID or, where no component has that ID,
/// by its designator (ryueda 11.F: round gate-kicad-1's `component show
/// <block>/C4` was refused, and an import's component IDs are derived).
/// A designator several components share is refused by name.
pub fn component_in(block: &BlockFiles, text: &str) -> Result<Id> {
    if let Ok(id) = Id::parse(text, "component")
        && block.components.contains_key(&id)
    {
        return Ok(id);
    }
    let by: Vec<&Id> = block
        .components
        .iter()
        .filter(|(_, c)| c.item.as_ref().ok().and_then(|c| c.refdes.as_deref()) == Some(text))
        .map(|(k, _)| k)
        .collect();
    match by.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Id::parse(text, "component").map_err(|_| {
            Error::new(
                Code::NotFound,
                format!(
                    "block {} has no component {text}, by ID or designator; `ryueda block show {}` lists them",
                    block.id, block.id
                ),
            )
            .with("reference", text)
        }),
        many => Err(Error::new(
            Code::InvalidParam,
            format!(
                "block {} has {} components designated {text}: give its ID (`ryueda block show {}`)",
                block.id,
                many.len(),
                block.id
            ),
        )
        .with("reference", text)),
    }
}

/// A pin, from `<block>/<component>/<pin>`.
/// Any form ryueda prints is read first ([`crate::refs::any`], ryueda
/// 15.D): `pico:c17/2`, `<board>:C17/2` (a pad), `C17/2`.
pub fn pin<'a>(p: &'a Project, text: &str) -> Result<(&'a BlockFiles, Id, String)> {
    let read = crate::refs::any_or_same(p, text, crate::refs::Want::Pin);
    let text = read.as_str();
    match text.splitn(3, '/').collect::<Vec<_>>().as_slice() {
        [b, c, pin] => {
            let block = block(p, b)?;
            let comp = component_in(block, c)?;
            if !block.components.contains_key(&comp) {
                return Err(
                    Error::new(Code::NotFound, format!("block {b} has no component {c}"))
                        .with("reference", text),
                );
            }
            Ok((block, comp, (*pin).to_owned()))
        }
        _ => Err(Error::new(
            Code::InvalidParam,
            "name a pin as <block>/<component>/<pin>",
        )
        .with("reference", text)),
    }
}

/// What a request's text names in `b`: `nc`, `rail:<id or name>`,
/// `port:<id or name>`, `bus:<id or name>` and `harness:<id or name>`
/// (an instance's bus and harness ports, plan 18.C), or a net of the
/// block by ID or name.
pub fn node(p: &Project, b: &BlockFiles, text: &str) -> Result<Node> {
    if text == NC {
        return Ok(Node::Nc);
    }
    let block = b.block.item.as_ref().ok();
    if let Some(name) = text.strip_prefix("bus:") {
        let found = block.and_then(|x| {
            x.buses
                .keys()
                .find(|k| k.as_str() == name)
                .or_else(|| x.buses.iter().find(|(_, y)| y.name == name).map(|(k, _)| k))
        });
        return found.cloned().map(Node::Bus).ok_or_else(|| {
            Error::new(Code::NotFound, format!("block {} has no bus {name}", b.id))
                .with("bus", name)
        });
    }
    if let Some(name) = text.strip_prefix("harness:") {
        let found = block.and_then(|x| {
            x.harnesses.keys().find(|k| k.as_str() == name).or_else(|| {
                x.harnesses
                    .iter()
                    .find(|(_, y)| y.name == name)
                    .map(|(k, _)| k)
            })
        });
        return found.cloned().map(Node::Harness).ok_or_else(|| {
            Error::new(
                Code::NotFound,
                format!("block {} has no harness {name}", b.id),
            )
            .with("harness", name)
        });
    }
    if let Some(r) = text.strip_prefix("rail:") {
        return p.conn.rail(r).cloned().map(Node::Rail).ok_or_else(|| {
            Error::new(Code::NotFound, format!("there is no rail {r}")).with("rail", r)
        });
    }
    if let Some(port) = text.strip_prefix("port:") {
        let found = b.block.item.as_ref().ok().and_then(|x| x.port(port));
        return found.cloned().map(Node::Port).ok_or_else(|| {
            Error::new(
                Code::PortNotFound,
                format!("block {} has no port {port}", b.id),
            )
            .with("port", port)
        });
    }
    if let Some(id) = b.net(text)? {
        return Ok(Node::Net(id.clone()));
    }
    // Any other form ryueda prints (ryueda 15.D): a rail by its name or
    // ID alone, `<block>/rail:<name>`, a net's ID in another case, or a
    // net of this block by its full reference.
    let full = if text.contains('/') {
        text.to_owned()
    } else {
        format!("{}/{text}", b.id)
    };
    if let Ok(c) = crate::refs::any(p, &full, crate::refs::Want::Node) {
        let rest = c.split_once('/').map_or(c.as_str(), |(_, r)| r);
        if let Some(r) = c
            .strip_prefix("rail:")
            .or_else(|| rest.strip_prefix("rail:"))
            && let Some(id) = p.conn.rail(r)
        {
            return Ok(Node::Rail(id.clone()));
        }
        if c.split_once('/')
            .is_some_and(|(blk, _)| blk == b.id.as_str())
            && let Some(id) = b.net(rest)?
        {
            return Ok(Node::Net(id.clone()));
        }
    }
    b.net(text)?.cloned().map(Node::Net).ok_or_else(|| {
        Error::new(
            Code::NetNotFound,
            format!("block {} has no net {text}; give --new to make one", b.id),
        )
        .with("net", text)
    })
}

/// How output writes a node of block `b`.
pub fn node_text(b: &Id, n: &Node) -> String {
    match n {
        Node::Net(id) => format!("{b}/{id}"),
        Node::Rail(id) => format!("rail/{id}"),
        Node::Port(id) => format!("{b}/port:{id}"),
        Node::Bus(id) => format!("{b}/bus:{id}"),
        Node::Harness(id) => format!("{b}/harness:{id}"),
        Node::Nc => NC.to_owned(),
    }
}

/// What a pin or an instance's port connects to, named as people read it
/// (#1218): a net of the block by its name (`SDA`), `rail GND`, `port
/// SDA`, `nc`; an ID where the object doesn't read.
pub fn node_name(p: &Project, block: &Id, n: &Node) -> String {
    let b = p.conn.blocks.get(block);
    match n {
        Node::Nc => "nc".into(),
        Node::Net(id) => b
            .and_then(|b| b.nets.get(id))
            .and_then(|n| n.item.as_ref().ok())
            .map_or_else(|| id.to_string(), |n| n.name.clone()),
        Node::Rail(id) => format!(
            "rail {}",
            p.conn
                .rails
                .get(id)
                .and_then(|r| r.item.as_ref().ok())
                .map_or_else(|| id.to_string(), |r| r.name.clone())
        ),
        Node::Port(id) => format!(
            "port {}",
            b.and_then(|b| b.block.item.as_ref().ok())
                .and_then(|x| x.ports.get(id))
                .map_or_else(|| id.to_string(), |x| x.name.clone())
        ),
        Node::Bus(id) => format!(
            "bus {}",
            b.and_then(|b| b.block.item.as_ref().ok())
                .and_then(|x| x.buses.get(id))
                .map_or_else(|| id.to_string(), |x| x.name.clone())
        ),
        Node::Harness(id) => format!(
            "harness {}",
            b.and_then(|b| b.block.item.as_ref().ok())
                .and_then(|x| x.harnesses.get(id))
                .map_or_else(|| id.to_string(), |x| x.name.clone())
        ),
    }
}

/// `invalid_param` for a pin given a bus or a harness: a pin meets one
/// net (plan 18.C).
pub fn one_net(n: Node, param: &str) -> Result<Node> {
    match n {
        Node::Bus(_) | Node::Harness(_) => Err(Error::new(
            Code::InvalidParam,
            "a pin connects to one net, a rail, a port or nc; a bus or harness maps an instance's bus or harness port (instance edit --port)",
        )
        .with("param", param)),
        n => Ok(n),
    }
}

/// An ID for a new object: the one asked for, if free, or a random one.
pub fn new_id(asked: Option<&str>, what: &str, taken: impl Fn(&str) -> bool) -> Result<Id> {
    new_named_id(asked, None, what, taken)
}

/// An ID for a new object called `name` (ryueda 18.B): the one asked
/// for, if free; else one read from its name (`name::design_id`), random
/// for an object with none.
pub fn new_named_id(
    asked: Option<&str>,
    name: Option<&str>,
    what: &str,
    taken: impl Fn(&str) -> bool,
) -> Result<Id> {
    match asked {
        Some(t) => {
            let id = Id::parse(t, what)?;
            if t == NC && what == "net" {
                return Err(Error::new(
                    Code::InvalidId,
                    format!("no net may take the ID {NC}: it marks a pin not connected"),
                )
                .with("id", t));
            }
            if taken(t) {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("there is already a {what} {t}"),
                )
                .with("id", t));
            }
            Ok(id)
        }
        None => crate::name::design_id(name, |s| taken(s) || (what == "net" && s == NC)),
    }
}

/// An empty text clears an optional field; any other sets it.
pub fn set_opt(field: &mut Option<String>, value: &Option<String>) {
    if let Some(v) = value {
        *field = (!v.is_empty()).then(|| v.clone());
    }
}

/// What names `node` in the project: pins (`<block>/<component>/<pin>`)
/// and instances' ports (`<block>/<instance>/<port>`), the first in
/// `within` only when given.
pub fn users(p: &Project, node: &Node, within: Option<&Id>) -> Vec<String> {
    let mut out = Vec::new();
    for (bid, b) in &p.conn.blocks {
        if within.is_some_and(|w| w != bid) {
            continue;
        }
        for (cid, c) in &b.components {
            let Ok(c) = &c.item else { continue };
            for (pin, n) in &c.pins {
                if n == node {
                    out.push(format!("{bid}/{cid}/{pin}"));
                }
            }
        }
        for (iid, i) in &b.instances {
            let Ok(i) = &i.item else { continue };
            for (port, n) in &i.ports {
                if n == node {
                    out.push(format!("{bid}/{iid}/{port}"));
                }
            }
        }
    }
    // A rail's copper on the boards too (ryueda 15.B, #1592: pins moved,
    // tracks left).
    if let (Node::Rail(r), None) = (node, within) {
        let net = format!("rail:{r}");
        for (board, b) in &p.boards {
            let tracks = b.tracks.iter().filter_map(|(i, l)| {
                let t = l.item.as_ref().ok()?;
                (t.net == net).then(|| format!("board/{board}/tracks/{i}"))
            });
            let vias = b.vias.iter().filter_map(|(i, l)| {
                let v = l.item.as_ref().ok()?;
                (v.net == net).then(|| format!("board/{board}/vias/{i}"))
            });
            let pours = b.pours.iter().filter_map(|(i, l)| {
                let x = l.item.as_ref().ok()?;
                (x.net == net).then(|| format!("board/{board}/pours/{i}"))
            });
            out.extend(tracks.chain(vias).chain(pours));
        }
    }
    out
}

/// The refusal of a change to what others still name.
pub fn has_dependents(what: &str, dependents: &[String]) -> Error {
    Error::new(
        Code::HasDependents,
        format!(
            "{} still name {what}; change them first",
            match dependents.len() {
                1 => dependents[0].clone(),
                n => format!("{} and {} more", dependents[0], n - 1),
            }
        ),
    )
    .with("dependents", dependents)
}

#[cfg(test)]
mod tests {
    #[test]
    fn kept_writes_go_content_first_then_index_files_then_deletions() {
        let w = |p: &str, some: bool| {
            (
                p.to_owned(),
                some.then(|| std::sync::Arc::<[u8]>::from(&b"x"[..])),
            )
        };
        let got: Vec<String> = super::ordered(vec![
            w("ryueda.json", true),
            w("blocks/b/block.json", true),
            w("blocks/b/nets/old.json", false),
            w("blocks/b/nets/new.json", true),
            w("boards/m/board.json", true),
            w("boards/m/tracks/t1.json", true),
        ])
        .into_iter()
        .map(|(p, _)| p)
        .collect();
        assert_eq!(
            got,
            [
                "blocks/b/nets/new.json",
                "boards/m/tracks/t1.json",
                "blocks/b/block.json",
                "boards/m/board.json",
                "ryueda.json",
                "blocks/b/nets/old.json",
            ]
        );
    }

    use super::*;

    /// A step of many files that fails part way (#2933) leaves the steps
    /// after it unwritten: no file that lists others, no record, and no
    /// temporary; what was there stays.
    #[test]
    fn a_step_that_fails_leaves_the_files_that_list_its_own_unwritten() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let all = || {
            let part = |k: usize| format!("blocks/b/components/c{k:03}.json");
            let w = |p: String| (p, Some("{}".to_owned()));
            let mut all: Vec<_> = (0..TOGETHER).map(|k| w(part(k))).collect();
            all.push(w("blocks/b/block.json".into()));
            all.push(w("imports/d.json".into()));
            all.push(("blocks/old/block.json".into(), None));
            ordered(all)
        };
        std::fs::create_dir_all(root.join("blocks/old")).unwrap();
        std::fs::write(root.join("blocks/old/block.json"), "old").unwrap();
        // A folder that isn't empty where a file goes: no rename replaces it.
        let blocked = root.join("blocks/b/components/c100.json");
        std::fs::create_dir_all(blocked.join("x")).unwrap();
        let e = put_files(root, all()).unwrap_err();
        assert!(e.details["path"].to_string().contains("c100"), "{e:?}");
        assert!(!root.join("blocks/b/block.json").exists());
        assert!(!root.join("imports").exists());
        assert!(root.join("blocks/old/block.json").exists());
        let left = std::fs::read_dir(root.join("blocks/b/components")).unwrap();
        let temporary = |n: String| crate::source::is_temporary(&n);
        assert!(
            !left
                .flatten()
                .any(|e| temporary(e.file_name().to_string_lossy().into()))
        );
        // And done once it can be.
        std::fs::remove_dir_all(&blocked).unwrap();
        put_files(root, all()).unwrap();
        assert!(root.join("imports/d.json").exists() && blocked.is_file());
        assert!(!root.join("blocks/old").exists());
    }

    /// A dry write of model files (bytes) is judged and previewed, and
    /// kept only by `keep` (ryueda 15.A): no refusal, nothing on disk.
    #[test]
    fn a_dry_run_carries_model_files() {
        let (dir, mut s) = crate::libcmd::part_data_tests::session_with_capacitor();
        let path = "library/models/blob.step".to_owned();
        let bytes: Arc<[u8]> = Arc::from(&b"ISO-10303-21;\nEND-ISO-10303-21;\n"[..]);
        s.begin_dry();
        commit_with(
            &mut s,
            "blob",
            Writes::default(),
            vec![(path.clone(), bytes.clone())],
        )
        .unwrap();
        assert!(!dir.path().join("board").join(&path).exists());
        keep(&mut s).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("board").join(&path)).unwrap(),
            &*bytes
        );
    }

    /// A write to a board's files is judged and taken on the project
    /// carried from the session's (ryueda 21.B): the design shared, the
    /// project what a read of the folder gives; a track naming a net its
    /// design lacks is refused with that fault, as before.
    #[test]
    fn a_board_write_is_carried_and_judged() {
        let (_d, p, _) = crate::board::shapes::tests::placed_on_disk(&[]);
        let mut s = Session::open(&p.root).unwrap();
        let before = s.project().clone();
        let track = |net: &str| {
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}}"#
            )
        };
        let net = crate::board::shapes::tests::a_net(&p);
        let mut w = Writes::default();
        w.0.push(("boards/b/tracks/t9.json".into(), Some(track(&net))));
        commit(&mut s, "a track", w).unwrap();
        assert!(s.project().shares_design(&before));
        let fresh = Project::load(&p.root).unwrap();
        assert_eq!(format!("{:#?}", s.project()), format!("{fresh:#?}"));
        let mut w = Writes::default();
        w.0.push((
            "boards/b/tracks/t10.json".into(),
            Some(track("no-such-net")),
        ));
        let e = commit(&mut s, "a bad track", w).unwrap_err();
        assert_eq!(e.code, Code::BoardNetNotFound, "{e:?}");
        assert!(!p.root.join("boards/b/tracks/t10.json").exists());
    }

    #[test]
    fn blobs_are_judged_with_the_writes_and_written_first() {
        use crate::footprint::Model;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let mut s = Session::open(&root).unwrap();
        let step: Arc<[u8]> = Arc::from(crate::library::tests::STEP);
        let mut fp = crate::footprint::tests::r0402();
        let Model::Step(m) = &mut fp.models[0].model else {
            panic!("r0402's model is a STEP model")
        };
        m.path = "library/models/m.step".into();
        m.blake3 = blake3::hash(&step).to_hex().to_string();
        let mut w = Writes::default();
        w.put(
            "library/footprints/m.json".into(),
            &fp,
            crate::footprint::KIND,
        );
        // Without the model, the footprint's model is missing: refused.
        let e = commit_with(&mut s, "t", w.clone(), Vec::new()).unwrap_err();
        assert_eq!(e.code, Code::ModelFileMissing, "{e:?}");
        assert!(!root.join("library/footprints/m.json").exists());
        commit_with(
            &mut s,
            "t",
            w,
            vec![("library/models/m.step".into(), step.clone())],
        )
        .unwrap();
        assert_eq!(
            std::fs::read(root.join("library/models/m.step")).unwrap(),
            &step[..]
        );
        assert!(s.project().faults().iter().all(|f| !f.is_error()));
    }

    #[test]
    fn errors_are_new_by_code_file_and_place() {
        let f = |code, path: &str, ptr: &str| {
            Fault::error(code, "x")
                .with("path", path)
                .with("pointer", ptr)
        };
        let before = [f(Code::NotFound, "a.json", "/of")];
        let after = [
            f(Code::NotFound, "a.json", "/of"),
            f(Code::NotFound, "b.json", "/of"),
            f(Code::NetNotFound, "a.json", "/of"),
            Fault::warning(Code::NetSinglePin, "w"),
        ];
        let added = added_errors(&before, &after);
        assert_eq!(added.len(), 2);
        let e = refused("net n", &added);
        assert_eq!(e.code, Code::NotFound);
        assert_eq!(e.details["faults"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn asked_ids_must_be_free_and_never_nc() {
        assert_eq!(
            new_id(Some("x"), "net", |s| s == "x").unwrap_err().code,
            Code::DuplicateId
        );
        assert_eq!(
            new_id(Some("nc"), "net", |_| false).unwrap_err().code,
            Code::InvalidId
        );
        assert_eq!(
            new_id(Some("nc"), "rail", |_| false).unwrap().as_str(),
            "nc"
        );
        assert_eq!(new_id(None, "net", |_| false).unwrap().as_str().len(), 10);
    }
}
