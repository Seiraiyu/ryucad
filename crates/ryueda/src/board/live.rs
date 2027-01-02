//! A board's state kept between requests (design 924, phase 9): its
//! pieces, shapes, connectivity and check, carried to each new state of
//! the files by comparing what they derive. After any update it says what
//! a check built from the files says (`tests/board_props.rs` holds this).

use super::drc::{self, BoardCheck};
use super::load::BoardFiles;
use super::shapes::{self, Pieces};
use crate::error::Result;
use crate::project::Project;
use std::sync::Arc;

/// How an update went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Update {
    /// Nothing the board derives from changed: its shapes, copper and
    /// findings held (the whole-board rules ran again to say so).
    Same,
    /// Edited in place.
    Edited,
    /// Built anew: the board file, its preset, its rules or its layers
    /// moved, or the old check was still shared.
    Rebuilt,
}

pub struct Live {
    pieces: Pieces,
    /// The pieces' chunks counted, for an edit of the shapes (21.C).
    spans: shapes::Spans,
    /// Always set but during an update, which takes it.
    check: Option<Arc<BoardCheck>>,
    /// The hash of what, when it changes, rebuilds from nothing.
    rules_key: [u8; 32],
    /// What the last update changed; `None` after a build.
    pub dirty: Option<drc::Dirty>,
    /// Whether it was built from nothing and never edited since, so it is
    /// a fresh check itself (#2170).
    whole: bool,
}

impl Live {
    pub fn build(p: &Project, b: &BoardFiles) -> Result<Live> {
        Live::build_over(p, b, &[])
    }

    /// [`Live::build`] reusing `prev`'s fills' tiles whose inputs held
    /// (ryueda 8.B, #1189): a rule change rebuilds the board but most of
    /// its pours' tiles see the same inputs.
    fn build_over(p: &Project, b: &BoardFiles, prev: &[super::pour::PourInfo]) -> Result<Live> {
        let pieces = shapes::pieces(p, b, None)?;
        let s = Arc::new(shapes::assemble(p, b, &pieces, prev)?);
        let check = Arc::new(drc::check_shapes(p, b, s)?);
        Ok(Live {
            spans: shapes::Spans::of(&pieces),
            pieces,
            check: Some(check),
            rules_key: rules_key(p, b),
            dirty: None,
            whole: prev.is_empty(),
        })
    }

    /// A copy whose updates leave this one as it is (ryueda 8.A's dry
    /// runs): its own check and copper, so an update edits them in place.
    pub fn fork(&self) -> Live {
        let c = self.check();
        let check = BoardCheck {
            shapes: c.shapes.clone(),
            conn: Arc::new((*c.conn).clone()),
            preset: c.preset.clone(),
            rules: c.rules.clone(),
            findings: c.findings.clone(),
            incomplete: c.incomplete,
            raw: c.raw.clone(),
            index: c.index.clone(),
            gaps: c.gaps.clone(),
            read: c.read.clone(),
            out: c.out.clone(),
            lint: c.lint.clone(),
            necks: c.necks.clone(),
            off: c.off.clone(),
            truncated: c.truncated.clone(),
            rounded: c.rounded.clone(),
            notes: c.notes.clone(),
            uncapped: c.uncapped.clone(),
            sums: c.sums.clone(),
        };
        Live {
            pieces: self.pieces.clone(),
            spans: self.spans.clone(),
            check: Some(Arc::new(check)),
            rules_key: self.rules_key,
            dirty: self.dirty.clone(),
            whole: self.whole,
        }
    }

    /// The board's check as it stands.
    pub fn check(&self) -> &Arc<BoardCheck> {
        self.check.as_ref().expect("a live board has its check")
    }

    /// Whether the state was built from nothing and never edited since:
    /// what a check with nothing kept says, by construction (#2170).
    pub(crate) fn whole(&self) -> bool {
        self.whole
    }

    /// What the pair rule (`pairs::judge`) says of `b` as `p` has it now,
    /// this state as it was: exactly what [`Live::update`]'s check would
    /// find by it, for a small part of the time (ryueda 27.D). `None`
    /// where this can't say so: the rules or the pieces' base would be
    /// built anew (a track can move what an impedance target's gap is
    /// solved against), or the board sets severities or waives one of them.
    pub(crate) fn pair_findings(
        &self,
        p: &Project,
        b: &BoardFiles,
    ) -> Result<Option<Vec<drc::Finding>>> {
        let _stage = crate::profile::stage("live.pair_findings");
        let c = self.check();
        let file = &c.rules.file;
        if !file.severity.is_empty() || rules_key(p, b) != self.rules_key {
            return Ok(None);
        }
        let pieces = shapes::pieces(p, b, Some(&self.pieces))?;
        if pieces.base != self.pieces.base {
            return Ok(None);
        }
        let s = shapes::BoardShapes {
            tracks: (pieces.by.values())
                .flat_map(|(_, piece)| piece.tracks.iter().cloned())
                .collect(),
            copper_layers: c.shapes.copper_layers,
            net_names: pieces.net_names.clone(),
            ..Default::default()
        };
        let found = super::pairs::judge(&s, b.id.as_ref(), &c.rules);
        let found = drc::named(found, &s);
        let waived = found.iter().any(|f| file.waivers.contains_key(&f.id));
        Ok((!waived).then_some(found))
    }

    /// Carries the state to `b` as `p` has it now.
    pub fn update(&mut self, p: &Project, b: &BoardFiles) -> Result<Update> {
        self.update_keeping(p, b).map(|(u, _)| u)
    }

    /// About how many bytes the state holds: a deliberate over-estimate
    /// of 2 KiB a copper item or hole and 48 bytes a pour vertex, for the
    /// session's keep limit (ryueda 8.B).
    pub fn weight(&self) -> usize {
        let c = self.check();
        let layout = &c.conn.built.layout;
        let items = layout.items.len() + layout.holes.len();
        let vertices: usize = c
            .shapes
            .pours
            .iter()
            .flat_map(|p| p.polygons.polygons.iter())
            .map(|g| g.outer.len() + g.holes.iter().map(Vec::len).sum::<usize>())
            .sum();
        items * 2048 + vertices * 48
    }

    /// [`Live::update`], giving back the state a rebuild replaced (ryueda
    /// 8.B): kept, an undo back to it needs no rebuild. An in-place edit
    /// gives none (its old state was edited).
    pub fn update_keeping(
        &mut self,
        p: &Project,
        b: &BoardFiles,
    ) -> Result<(Update, Option<Live>)> {
        // Whatever this update does, but a build from nothing.
        self.whole = false;
        let stage = crate::profile::stage("live.rules_key");
        let key = rules_key(p, b);
        drop(stage);
        if key != self.rules_key {
            let pours = self.check().shapes.pours.clone();
            let old = std::mem::replace(self, Live::build_over(p, b, &pours)?);
            return Ok((Update::Rebuilt, Some(old)));
        }
        let stage = crate::profile::stage("live.pieces");
        let pieces = shapes::pieces(p, b, Some(&self.pieces))?;
        drop(stage);
        // A net renamed in the design (ryueda 18.B) moves no piece, but
        // every finding names nets from the shapes, and the kept check's
        // raw findings were named with the old names: rebuild.
        let renamed = !Arc::ptr_eq(&pieces.net_names, &self.pieces.net_names)
            && pieces.net_names != self.pieces.net_names;
        if pieces.base != self.pieces.base || renamed {
            let pours = self.check().shapes.pours.clone();
            let old = std::mem::replace(self, Live::build_over(p, b, &pours)?);
            return Ok((Update::Rebuilt, Some(old)));
        }
        let stage = crate::profile::stage("live.assemble");
        // A moved outline (a part's edge cut, ryueda 9.A) changes every
        // edge finding, which are scoped: rebuild, the old state whole.
        let st = crate::profile::stage("live.outline");
        let outline = shapes::outline_of(p, b, &pieces)?;
        drop(st);
        if outline.region != self.check().shapes.outline
            || outline.edges != self.check().shapes.edges
        {
            drop(stage);
            let pours = self.check().shapes.pours.clone();
            let old = std::mem::replace(self, Live::build_over(p, b, &pours)?);
            return Ok((Update::Rebuilt, Some(old)));
        }
        // The old shapes are edited into the new when nothing else holds
        // them (21.C, #1130), boards that leave unused copper out too
        // (ryueda 25.A: flash is undone first and done again); what reads
        // the old ones below reads their pours, outline and edges, and
        // the vias and pads they flashed, left in their place. Else
        // assembled whole.
        // What assembling reads that can fail was read above (the board by
        // `outline_of`, the rules under `rules_key`), before the old
        // shapes are given up.
        // The objects whose hash moved, from the chunks the write copied
        // (21.C).
        let moved: Vec<_> = self
            .pieces
            .by
            .pairs(&pieces.by)
            .into_iter()
            .filter(|(_, a, b)| a.map(|x| &x.0) != b.map(|x| &x.0))
            .collect();
        let held = moved.is_empty();
        // The vias and pads the old shapes left copper out of, as flashed
        // (ryueda 25.A): the delta puts a changed one so.
        let st = crate::profile::stage("live.flashed");
        let old_flashed = shapes::FlashedCopper::of(&self.check().shapes);
        drop(st);
        // The last check's rules, while `rules_key` held as it did above.
        let known = Some(shapes::Held {
            rules: self.check().rules.resolved(),
            outline,
        });
        // A term `Rules` gains that `rules_key` doesn't hash fails here, in
        // every debug test that edits a board.
        debug_assert!(
            known.as_ref().is_some_and(|k| {
                super::rules::of(p, b).is_ok_and(|r| format!("{:?}", k.rules) == format!("{r:?}"))
            }),
            "the last check's rules aren't the board's, though rules_key held"
        );
        let mut next_spans = None;
        let reflashed: Vec<shapes::Reflashed>;
        let taken = self
            .check
            .as_mut()
            .and_then(Arc::get_mut)
            .and_then(|c| Arc::get_mut(&mut c.shapes))
            .map(std::mem::take);
        let s = match taken {
            Some(old) => {
                let (new, pours, spans, re) = shapes::assemble_edit_with(
                    p,
                    b,
                    &self.pieces,
                    &pieces,
                    old,
                    &self.spans,
                    known,
                )?;
                next_spans = Some(spans);
                reflashed = re;
                let left = super::shapes::BoardShapes {
                    pours,
                    outline: new.outline.clone(),
                    edges: new.edges.clone(),
                    copper_layers: new.copper_layers,
                    name: new.name.clone(),
                    id: new.id.clone(),
                    ..Default::default()
                };
                let c =
                    Arc::get_mut(self.check.as_mut().expect("taken above")).expect("held by none");
                c.shapes = Arc::new(left);
                Arc::new(new)
            }
            None => {
                let _whole = crate::profile::stage("live.assemble_whole");
                let new = shapes::assemble(p, b, &pieces, &self.check().shapes.pours)?;
                reflashed = shapes::reflashed_between(&self.check().shapes, &new);
                Arc::new(new)
            }
        };
        drop(stage);
        let same = held && s.pours == self.check().shapes.pours;
        if same {
            // The copper and the shapes held, but the whole-board rules
            // read the design too (unplaced parts, constraints): they run
            // again, and the scoped rules keep every finding, judging an
            // empty dirty set (a review of 7.E found a component added
            // to the schematic left `board_unplaced` stale).
            let _stage = crate::profile::stage("live.recheck");
            let old = self.check().clone();
            // The copper held: nothing changed, every pour gap stands.
            let mut dirty = drc::Dirty {
                moved: Some(Default::default()),
                ..drc::Dirty::default()
            };
            let mut c = drc::check_edit(
                p,
                b,
                s.clone(),
                old.conn.clone(),
                Some((
                    (old.raw.clone(), old.index.clone(), old.gaps.clone()),
                    &mut dirty,
                )),
                Some((old.preset.clone(), old.rules.clone(), old.read.clone())),
                None,
            )?;
            c.sums = old.sums.clone().carried(&dirty.refs);
            let moved = c.findings != old.findings;
            self.check = Some(Arc::new(c));
            self.spans = match next_spans {
                Some(sp) => sp,
                None => self.spans.carried(&self.pieces, &pieces),
            };
            self.pieces = pieces;
            self.dirty = Some(dirty);
            return Ok((if moved { Update::Edited } else { Update::Same }, None));
        }
        let board = b.id.to_string();
        let old_shapes = self.check().shapes.clone();
        let sums = self.check().sums.clone();
        // The copper is edited in place when nothing else holds it, else
        // a copy of it (ryueda 21.C: a dry run edits the kept state, and a
        // caller may still hold its check; never a rebuild for that).
        let old = self.check.take().expect("a live board has its check");
        let taken = Some(match Arc::try_unwrap(old) {
            Ok(c) => {
                let conn = Arc::try_unwrap(c.conn).unwrap_or_else(|shared| {
                    let _s = crate::profile::stage("live.copy");
                    (*shared).clone()
                });
                (
                    conn,
                    (c.raw, c.index, c.gaps),
                    (c.preset, c.rules, c.read),
                    Some((c.out, c.findings)),
                )
            }
            Err(shared) => {
                let _s = crate::profile::stage("live.copy");
                (
                    (*shared.conn).clone(),
                    (
                        shared.raw.clone(),
                        shared.index.clone(),
                        shared.gaps.clone(),
                    ),
                    (
                        shared.preset.clone(),
                        shared.rules.clone(),
                        shared.read.clone(),
                    ),
                    None,
                )
            }
        });
        let stage = crate::profile::stage("live.apply");
        // A board leaving unused via or pad copper out (ryueda 22.B) puts a
        // changed object's vias and pads as flashed, and every via and pad
        // whose flashed copper the edit moved (ryueda 25.A).
        let delta = super::connect::Delta {
            was: &self.pieces,
            now: &pieces,
            old_pours: &old_shapes.pours,
            old_flashed: old_flashed.as_ref(),
            reflashed: &reflashed,
        };
        let applied = taken.and_then(|(mut conn, raw, held, given)| {
            conn.apply_delta(&board, &s, Some(&delta))
                .map(|ch| (conn, raw, held, given, ch))
        });
        match applied {
            Some((conn, raw, held, given, changed)) => {
                drop(stage);
                let stage = crate::profile::stage("live.dirty");
                let mut dirty = dirty_of(
                    &board,
                    &conn.built,
                    &self.pieces,
                    &pieces,
                    &reflashed,
                    changed,
                );
                dirty.planes = planes(&old_shapes.pours) != planes(&s.pours);
                // The scoped rules find the dirty objects in the pieces
                // where the shapes are theirs (ryueda 21.C, #1127).
                dirty.pieces = (!flashing(&s)).then(|| pieces.clone());
                // An edit that dirties most of the board is judged whole:
                // no slower, and the edit path stays for small edits.
                // A room's edit moves which items its rule scopes take
                // (ryueda 16.E): judged whole too.
                let most = 2 * dirty.objs.len() > pieces.by.len().max(1)
                    || dirty
                        .objs
                        .iter()
                        .any(|o| matches!(o, super::shapes::Obj::Room(_)));
                let prev = (!most).then_some((raw, &mut dirty));
                drop(stage);
                let _stage = crate::profile::stage("live.check");
                let mut c = drc::check_edit(p, b, s, Arc::new(conn), prev, Some(held), given)?;
                // A part's or a room's edit moves what a scope says of what
                // it didn't write (a part's side and rooms): all is priced
                // again then.
                let scopes = (dirty.objs.iter()).any(|o| {
                    use super::shapes::Obj;
                    matches!(o, Obj::Placement(_) | Obj::Room(_))
                });
                if !most && !scopes {
                    c.sums = sums.carried(&dirty.refs);
                }
                self.check = Some(Arc::new(c));
                // Assembled whole: counted again by the next edit, if any.
                self.spans = next_spans.unwrap_or_default();
                self.pieces = pieces;
                self.dirty = Some(dirty);
                Ok((Update::Edited, None))
            }
            None => {
                *self = Live::build(p, b)?;
                Ok((Update::Rebuilt, None))
            }
        }
    }
}

/// Each layer's pours as a via's hole there is cut by them.
fn planes(pours: &[super::pour::PourInfo]) -> std::collections::BTreeSet<(usize, &str, i64)> {
    (pours.iter())
        .map(|p| (p.layer, p.net.as_str(), p.rules.clearance.value))
        .collect()
}

/// The dirty set of an update: the copper's changes, every object whose
/// piece changed (new, gone or hashed differently), and the references
/// of those objects in the old shapes and the new.
fn dirty_of(
    board: &str,
    built: &super::layout::Built,
    was: &Pieces,
    now: &Pieces,
    reflashed: &[super::shapes::Reflashed],
    changed: super::connect::Changed,
) -> drc::Dirty {
    use super::shapes::Obj;
    // What the edit changed, before the widening below (plan 1478
    // addendum 7).
    let mut moved = changed.keys.clone();
    moved.extend(changed.resolved);
    let mut d = drc::Dirty {
        keys: changed.keys,
        refs: changed.refs,
        marks: changed.marks,
        moved: Some(moved),
        ..drc::Dirty::default()
    };
    // The objects whose hash moved, from the chunks the write copied
    // (21.C): those shared hold every other.
    for (k, a, b) in was.by.pairs(&now.by) {
        if a.map(|x| &x.0) != b.map(|x| &x.0) {
            d.objs.insert(k.clone());
        }
    }
    // Each dirty object's references, from its pieces old and new (the
    // shapes concatenate them; the old shapes may be edited by now).
    for ps in [was, now] {
        for o in &d.objs {
            if let Some((_, x)) = ps.by.get(o) {
                d.nets.extend(x.tracks.iter().map(|t| t.net.clone()));
                d.nets.extend(x.vias.iter().map(|v| v.net.clone()));
                d.nets.extend(x.pads.iter().filter_map(|p| p.net.clone()));
                for t in &x.tracks {
                    let ends = super::pairs::edges(t);
                    let ends = ends.iter().flat_map(|e| [e.start(), e.end()]);
                    d.corners.extend(ends.map(|p| (t.layer, p)));
                }
            }
            match o {
                Obj::Placement(r) => {
                    // The part by its occurrence: a finding names it so
                    // where a merge gave two parts one label (#1615).
                    d.refs.insert(format!("{board}:{r}"));
                    let Some((_, x)) = ps.by.get(o) else { continue };
                    // Its label (`<board>:<label>`), which silk findings
                    // name it by, from all it draws: a footprint may have
                    // no courtyard to take it from (#1913).
                    d.refs
                        .extend(x.layers.iter().map(|(_, owner, _)| owner.clone()));
                    d.refs.extend(
                        x.pads
                            .iter()
                            .filter(|x| &x.occurrence == r)
                            .map(|x| x.reference.clone()),
                    );
                    d.refs.extend(
                        x.courtyards
                            .iter()
                            .filter(|x| &x.occurrence == r)
                            .map(|x| x.owner.clone()),
                    );
                    d.refs.extend(
                        x.keepouts
                            .iter()
                            .filter(|x| x.part.as_deref() == Some(r.as_str()))
                            .map(|x| x.reference.clone()),
                    );
                    d.refs.extend(
                        x.copper_graphics
                            .iter()
                            .filter(|x| x.occurrence() == Some(r.as_str()))
                            .map(|x| x.reference.clone()),
                    );
                    d.refs.extend(x.holes.iter().filter(|x| matches!(&x.of, super::shapes::HoleOf::Pad { occ, .. } if occ == r)).map(|x| x.owner.clone()));
                }
                Obj::Track(_) | Obj::Via(_) | Obj::Hole(_) | Obj::Drawing(_) | Obj::Room(_) => {}
                Obj::Keepout(id) => {
                    let end = format!(":keepout/{id}");
                    for (_, x) in ps.by.values() {
                        d.refs.extend(
                            x.keepouts
                                .iter()
                                .filter(|x| x.reference.ends_with(&end))
                                .map(|x| x.reference.clone()),
                        );
                    }
                }
            }
        }
    }
    // Vias and pads whose flashed copper moved with no edit of their own
    // (ryueda 22.B): their rings and minimums are judged again, and the
    // regional rules see their copper change (ryueda 25.A). Only a board
    // leaving unused copper out has any.
    for r in reflashed {
        d.refs.insert(r.reference.clone());
        d.pads.extend(r.pad.clone());
        // Its net's rules read the layers its copper is on (ryueda 16.H).
        if let Some((_, x)) = now.by.get(&r.obj) {
            d.nets.extend(
                x.vias
                    .iter()
                    .filter(|v| Some(&v.id) == r.via.as_ref())
                    .map(|v| v.net.clone()),
            );
            d.nets.extend(
                x.pads
                    .iter()
                    .filter(|p| p.reference == r.reference)
                    .filter_map(|p| p.net.clone()),
            );
        }
        if let Some(m) = r.bounds {
            d.marks.push(m);
        }
    }
    for o in &d.objs {
        match o {
            Obj::Track(id) => d.refs.insert(format!("{board}:track/{id}")),
            Obj::Via(id) => d.refs.insert(format!("{board}:via/{id}")),
            Obj::Hole(id) => d.refs.insert(format!("{board}:hole/{id}")),
            Obj::Drawing(id) => d.refs.insert(format!("{board}:drawing/{id}")),
            Obj::Keepout(id) => d.refs.insert(format!("{board}:keepout/{id}")),
            Obj::Room(id) => d.refs.insert(format!("{board}:room/{id}")),
            Obj::Placement(_) => false,
        };
    }
    // Every layout key a dirty reference names: a pair rule asks the
    // copper about all of a reference's keys (a pad on each layer, a via
    // on each of its span).
    // Found by reference (ryueda 21.C): `keys_named` holds each key under
    // its reference and its `#` owner, as `Scope::reference` matches them.
    let widen: Vec<super::layout::Key> = d
        .refs
        .iter()
        .flat_map(|r| built.keys_named(r))
        .filter(|k| !d.keys.contains(*k))
        .cloned()
        .collect();
    d.keys.extend(widen);
    d
}

/// Whether a board leaves some via's or pad's unused copper out: its
/// shapes then aren't their pieces concatenated.
fn flashing(s: &super::shapes::BoardShapes) -> bool {
    s.vias.iter().any(|v| !v.unused.is_keep()) || s.pads.iter().any(|p| !p.unused.is_keep())
}

/// What, when it changes, makes the board's state build anew: its rules
/// file, the board file, its preset and the design's nets' classes.
fn rules_key(p: &Project, b: &BoardFiles) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.board-rules-key.1");
    if let Some(r) = &b.rules {
        h.update(format!("{:?}", r.item.as_ref().ok()).as_bytes());
    }
    // Board lint's thresholds (ryueda 16.H): they change what its rules
    // find; its weights and severities only price the findings.
    // Those of the project and the organisation too, and what any of their
    // scopes ask of the board (ryueda 16.I).
    let lint = super::lint::prefs(p, b).key();
    if !lint.is_empty() {
        h.update(b"lint");
        h.update(lint.as_bytes());
    }
    if let Ok(f) = &b.board.item {
        h.update(serde_json::to_string(f).unwrap_or_default().as_bytes());
        if let Some(pr) = super::preset::resolve(p, &f.preset) {
            h.update(serde_json::to_string(&*pr).unwrap_or_default().as_bytes());
        }
        // What `Rules::new` reads of the nets, as it reads them (its
        // classes, pairs and impedance targets): a term it gains is hashed
        // here with it.
        if let Ok(n) = crate::netlist::flattened(p, &f.design) {
            let terms = super::rules::NetTerms::of(&n);
            h.update(format!("{terms:?}").as_bytes());
            // What each layer's line is referenced to, which the tracks and
            // pours on the layers decide (#2393): the rules hold lines and
            // solves only where some net has a target.
            if !terms.target_of.is_empty() {
                let s = super::stackup::on(&p.presets, b, f);
                if super::stackup::judge(&s).is_empty() {
                    for l in 0..s.copper() {
                        h.update(format!("{:?}", super::stackup::references(&s, l)).as_bytes());
                    }
                }
            }
        }
        // What `Rules::with_parts` reads (ryueda 16.A's part and footprint
        // terms).
        if let Ok((n, occs)) = super::occ::occurrences(p, &f.design) {
            // With each footprint's pitch, which puts a part in
            // `rule:ryueda-fine-pitch`'s class (ryueda 16.E, #1976 review):
            // once per footprint, since a pitch is quadratic in its pads.
            let mut pitches = std::collections::BTreeMap::new();
            for o in &occs {
                let pitch = *pitches
                    .entry(o.footprint_ref.clone())
                    .or_insert_with(|| o.footprint.and_then(super::under::footprint_pitch));
                h.update(
                    format!(
                        "{}={:?}/{:?}/{:?}/{:?};",
                        o.reference, o.refdes, o.footprint_ref, pitch, o.libraries
                    )
                    .as_bytes(),
                );
            }
            // And their categories (ryueda 16.D).
            h.update(format!("{:?}", super::rules::part_categories(p, &f.design, &n)).as_bytes());
        }
    }
    *h.finalize().as_bytes()
}

/// What a check says, as one string to compare: its findings, islands,
/// uncertain contacts and fills (each pour's polygons, regions' places,
/// islands removed, uncertain regions and thermals; not the tiles and
/// grown obstacles it keeps for the next fill).
pub fn said(c: &BoardCheck) -> String {
    let fills: Vec<String> = c
        .shapes
        .pours
        .iter()
        .map(|f| {
            format!(
                "{} {} {} {:?} {:?} {:?} {} {:?} {:?}",
                f.id,
                f.net,
                f.layer,
                f.rules,
                f.polygons,
                f.places,
                f.islands_removed,
                f.uncertain,
                f.thermals
            )
        })
        .collect();
    format!(
        "{}\n{}\n{:?}\n{:?}\n{}",
        serde_json::to_string(&c.findings).unwrap_or_default(),
        // Board lint's, which an edit keeps as it keeps DRC's (16.H).
        serde_json::to_string(&c.lint.iter().map(|f| &**f).collect::<Vec<_>>()).unwrap_or_default(),
        // The carried view, which a rebuild builds afresh (ryueda 21.C).
        c.conn.view.iter().map(|i| &**i).collect::<Vec<_>>(),
        c.conn.copper.uncertain(),
        fills.join("\n")
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    impl Live {
        /// The state as an edit that lost every finding would leave it:
        /// for what must not trust a kept check (#2170).
        pub(crate) fn lose_findings(&mut self) {
            let c = Arc::get_mut(self.check.as_mut().unwrap()).expect("held by none");
            c.findings.clear();
            c.out.clear();
            c.raw.clear();
            c.index.clear();
            self.whole = false;
        }
    }
    use crate::board::shapes::tests::{placed, placed_with};

    /// A `placed` board with these tracks (ID, points, net's own) and
    /// other files, one net's all.
    fn with_tracks(
        net: &str,
        tracks: &[(&str, &[[i64; 2]])],
        extra: &[(String, String)],
    ) -> (tempfile::TempDir, Project, crate::id::Id) {
        let mut files: Vec<(String, String)> = extra.to_vec();
        for (id, points) in tracks {
            files.push((
                format!("boards/b/tracks/{id}.json"),
                serde_json::json!({"format": 1, "kind": "ryueda.track", "layer": "bottom",
                    "net": net, "points": points, "width_nm": 200_000})
                .to_string(),
            ));
        }
        placed_with(&files)
    }

    /// A write prices only the lint findings it made or moved (ryueda 16.K,
    /// #2367); a part's edit, or other preferences, price them all again.
    #[test]
    fn a_write_prices_only_what_moved() {
        use crate::board::lint::{Lints, Prefs, Sums, summed};
        // Right angles, far from each other.
        let bent = |x: i64| [[x, 0], [x + 900_000, 0], [x + 900_000, 900_000]];
        let many: Vec<(String, [[i64; 2]; 3])> = (0..12)
            .map(|k| (format!("t{k}"), bent(3_000_000 * k)))
            .collect();
        let of = |v: &[(String, [[i64; 2]; 3])]| {
            let files: Vec<(String, String)> = (v.iter())
                .map(|(id, points)| {
                    // Each its own net: a net's findings are judged whole.
                    let v = serde_json::json!({"format": 1, "kind": "ryueda.track",
                        "layer": "bottom", "net": format!("n{id}"), "points": points,
                        "width_nm": 200_000});
                    (format!("boards/b/tracks/{id}.json"), v.to_string())
                })
                .collect();
            placed_with(&files)
        };
        let (_d, p, id) = of(&many);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let lints = Lints::default();
        summed();
        let first = Sums::of(live.check(), &lints);
        let all = summed();
        assert!(all >= 12, "{all}");
        Sums::of(live.check(), &lints);
        assert_eq!(summed(), 0, "the same check, the same sums");
        // One track moved.
        let mut moved = many.clone();
        moved[5].1 = bent(3_000_000 * 5 + 400_000);
        let (_d2, p2, _) = of(&moved);
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        let then = Sums::of(live.check(), &lints);
        let some = summed();
        assert!((1..=4).contains(&some), "{some} of {all}");
        assert!(then.score == first.score && !then.findings().is_empty());
        // Other prices: every one.
        let other: Prefs = serde_json::from_value(serde_json::json!({"normalise_per": 7})).unwrap();
        Sums::of(live.check(), &other.into());
        assert!(summed() >= 12);
    }

    /// #2183: a track between two others decides whether they are
    /// neighbours, so taken out, put back or moved, the two are judged
    /// again though neither changed.
    #[test]
    fn tracks_that_become_neighbours_are_judged_again() {
        let net = crate::board::shapes::tests::a_net(&placed().1);
        const MM: i64 = 1_000_000;
        let from = [30 * MM, 30 * MM];
        let to = |x: i64, y: i64| [from, [(30 + x) * MM, (30 + y) * MM]];
        let (a, mid, b) = (to(8, 0), to(8, 3), to(6, 6));
        let away = [[10 * MM, 40 * MM], [18 * MM, 40 * MM]];
        let rules = (
            "boards/b/rules.json".to_owned(),
            r#"{"defaults":{"acute_angle_min_mdeg":80000},"format":3,"kind":"ryueda.board-rules"}"#
                .to_owned(),
        );
        let boards = [
            with_tracks(
                &net,
                &[("a", &a), ("b", &b), ("m", &mid)],
                std::slice::from_ref(&rules),
            ),
            with_tracks(&net, &[("a", &a), ("b", &b)], std::slice::from_ref(&rules)),
            with_tracks(
                &net,
                &[("a", &a), ("b", &b), ("m", &mid)],
                std::slice::from_ref(&rules),
            ),
            with_tracks(
                &net,
                &[("a", &a), ("b", &b), ("m", &away)],
                std::slice::from_ref(&rules),
            ),
            with_tracks(&net, &[("a", &a), ("b", &b), ("m", &mid)], &[rules]),
        ];
        let id = &boards[0].2;
        let acute = |c: &BoardCheck| {
            (c.findings.iter())
                .filter(|f| f.code == crate::error::Code::CopperAcuteAngle)
                .count()
        };
        let mut live = Live::build(&boards[0].1, &boards[0].1.boards[id]).unwrap();
        let mut found = vec![acute(live.check())];
        for (_, p, _) in &boards[1..] {
            assert_eq!(live.update(p, &p.boards[id]).unwrap(), Update::Edited);
            found.push(acute(live.check()));
            let fresh = crate::board::drc::check(p, &p.boards[id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh));
        }
        assert_eq!(found, [2, 1, 2, 1, 2]);
    }

    /// #2210: a pour that shrinks, grows or goes takes tracks, vias and
    /// pads out of an `in_pour` rule and puts them under it, though none
    /// of them changed.
    #[test]
    fn what_a_pour_let_go_or_took_in_is_judged_again() {
        use crate::board::file::CopperLayer::{Bottom, Top};
        const MM: i64 = 1_000_000;
        let first = placed().1;
        let id = crate::id::Id::parse("b", "board").unwrap();
        let shapes = crate::board::shapes::build(&first, &first.boards[&id]).unwrap();
        let pad = (shapes.pads.iter())
            .find(|p| p.net.is_some() && p.top)
            .expect("a pad of a net");
        let net = pad.net.clone().unwrap();
        let at = pad.copper.bounds().unwrap();
        let rules = (
            "boards/b/rules.json".to_owned(),
            r#"{"format":3,"kind":"ryueda.board-rules","defaults":{"connect":{"style":"solid"}},
              "scoped":{"p":{"priority":1,"scope":{"in_pour":true},
              "set":{"edge_clearance_nm":40000000,"smd_entry":{"sides":"ends","corners":"forbid","angle":"axis"}}}}}"#
                .to_owned(),
        );
        let via = (
            "boards/b/vias/v1.json".to_owned(),
            serde_json::json!({"format": 1, "kind": "ryueda.via", "net": net, "at": [36 * MM, 36 * MM],
                "drill_nm": 300_000, "diameter_nm": 600_000})
            .to_string(),
        );
        // A track into the pad at a slant, beside the ones under the pour.
        let slant = (
            "boards/b/tracks/s.json".to_owned(),
            serde_json::json!({"format": 1, "kind": "ryueda.track", "layer": "top", "net": net,
                "points": [[at.min.x / 2 + at.max.x / 2, at.min.y / 2 + at.max.y / 2],
                    [at.max.x + MM, at.max.y + 2 * MM]], "width_nm": 150_000})
            .to_string(),
        );
        // Both sides poured to `y`: over the pad on top, over the rest below.
        let board = |far: Option<i64>| {
            let mut files = vec![rules.clone(), via.clone(), slant.clone()];
            if let Some(y) = far {
                for (pid, layer, from) in [("pt", Top, MM), ("pb", Bottom, 25 * MM)] {
                    let mut p = rect_pour(&net, layer, [MM, from], [49 * MM, from + y], 0);
                    p.islands = crate::board::pour::Islands::Keep;
                    files.push(pour_file(pid, &p));
                }
            }
            with_tracks(
                &net,
                &[("t1", &[[33 * MM, 33 * MM], [35 * MM, 33 * MM]])],
                &files,
            )
        };
        let (big, small, none) = (board(Some(20 * MM)), board(Some(3 * MM)), board(None));
        let edge = |c: &BoardCheck| {
            let near = |what: &str| {
                (c.findings.iter())
                    .filter(|f| f.code == crate::error::Code::DrcEdgeClearance)
                    .any(|f| f.refs.iter().any(|r| r == what) && f.details["rule"] == "rule:p")
            };
            [near("b:track/t1"), near("b:via/v1"), near(&pad.reference)]
        };
        let entry = |c: &BoardCheck| {
            (c.findings.iter().chain(c.lint.iter().map(|f| &**f)))
                .filter(|f| f.code == crate::error::Code::SmdEntry)
                .count()
        };
        let mut live = Live::build(&big.1, &big.1.boards[&id]).unwrap();
        assert_eq!(
            edge(live.check()),
            [true; 3],
            "{:#?}",
            live.check().findings
        );
        assert!(entry(live.check()) > 0);
        for (to, inside) in [(&small, false), (&big, true), (&none, false), (&big, true)] {
            let p = &to.1;
            assert_eq!(live.update(p, &p.boards[&id]).unwrap(), Update::Edited);
            let fresh = crate::board::drc::check(p, &p.boards[&id]).unwrap();
            assert_eq!(edge(&fresh), [inside; 3]);
            assert_eq!(said(live.check()), said(&fresh));
        }
    }

    /// Review of #1587: when nothing drawn moves, the kept state still
    /// takes the project's net names. (A rail renamed today rebuilds, so
    /// the names are planted stale here to reach that branch.)
    #[test]
    fn a_kept_state_takes_the_projects_net_names() {
        let (_d, p, id) = placed();
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let fresh = live.check().shapes.net_names.clone();
        let mut c = Arc::try_unwrap(live.check.take().unwrap())
            .ok()
            .expect("the only holder");
        let mut s = (*c.shapes).clone();
        s.net_names = Arc::new(
            fresh
                .keys()
                .map(|k| (k.clone(), "STALE".to_owned()))
                .collect(),
        );
        c.shapes = Arc::new(s);
        live.check = Some(Arc::new(c));
        assert_eq!(live.update(&p, &p.boards[&id]).unwrap(), Update::Same);
        assert_eq!(live.check().shapes.net_names, fresh);
    }

    #[test]
    fn a_rebuild_gives_back_the_state_it_replaced() {
        let (_d, p, id) = crate::board::shapes::tests::placed();
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let before = Arc::as_ptr(live.check());
        // A rule change rebuilds.
        let rules =
            r#"{"defaults":{"clearance_nm":200000},"format":1,"kind":"ryueda.board-rules"}"#;
        let (_d2, p2, _) = crate::board::shapes::tests::placed_with(&[(
            "boards/b/rules.json".into(),
            rules.into(),
        )]);
        let (how, old) = live.update_keeping(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(how, Update::Rebuilt);
        let old = old.expect("a rebuild gives back the old state");
        assert_eq!(
            Arc::as_ptr(old.check()),
            before,
            "the very state, not a copy"
        );
        assert!(old.weight() > 0);
        // An in-place edit gives none back.
        let net = crate::board::shapes::tests::a_net(&p2);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[2000000,1000000]],"width_nm":250000}}"#
        );
        let (_d3, p3, _) = crate::board::shapes::tests::placed_with(&[
            ("boards/b/rules.json".into(), rules.into()),
            ("boards/b/tracks/t9.json".into(), track),
        ]);
        let (how, old) = live.update_keeping(&p3, &p3.boards[&id]).unwrap();
        assert_eq!(how, Update::Edited);
        assert!(old.is_none());
    }

    /// #1976 review: a footprint's pads closing in (its pitch, which
    /// puts a part in `rule:ryueda-fine-pitch`'s class) rebuilds the
    /// rules, as a fresh check reads it, though its reference is the same.
    #[test]
    fn a_footprints_pitch_change_rebuilds_the_rules() {
        let (_d, p, id) = placed();
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let (_d2, mut p2, _) = placed();
        let mut moved = false;
        for lib in Arc::make_mut(&mut p2.libraries).values_mut().flatten() {
            for f in lib.footprints.values_mut() {
                if let Ok(f) = f.item.as_mut() {
                    for pad in f.pads.values_mut() {
                        pad.at = [pad.at[0] / 10, pad.at[1] / 10];
                        moved = true;
                    }
                }
            }
        }
        assert!(moved);
        assert_ne!(
            rules_key(&p, &p.boards[&id]),
            rules_key(&p2, &p2.boards[&id])
        );
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Rebuilt);
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(said(live.check()), said(&fresh));
    }

    /// Board lint's thresholds change what its rules find, so they move
    /// the rules key; its weights only price findings, so they don't
    /// (ryueda 16.H).
    #[test]
    fn lint_thresholds_move_the_rules_key_and_weights_dont() {
        let (_d, p, id) = placed();
        let with = |l: crate::board::lint::Prefs| {
            let mut b = p.boards[&id].clone();
            b.lint = Some(crate::library::Loaded {
                item: Ok(l),
                faults: Vec::new(),
            });
            rules_key(&p, &b)
        };
        let none = rules_key(&p, &p.boards[&id]);
        let mut weighted = crate::board::lint::Prefs::default();
        weighted.weights.insert("pcb_jog".into(), 9);
        assert_eq!(with(weighted.clone()), none);
        weighted
            .params
            .entry("pcb_jog".into())
            .or_default()
            .insert("jog_max_nm".into(), 100_000);
        assert_ne!(with(weighted), none);
        // ryueda 16.I: a scoped weight only prices; its threshold, and what
        // its scope asks of the board, are the check's.
        let scoped = |v: serde_json::Value| {
            let mut l = crate::board::lint::Prefs::default();
            let v = serde_json::from_value(v).unwrap();
            l.scoped.insert(crate::id::Id::parse("s", "id").unwrap(), v);
            with(l)
        };
        use serde_json::json;
        assert_eq!(
            scoped(json!({"priority": 1, "rule": "pcb_jog", "scope": {"net": "A"}, "weight": 3})),
            none
        );
        assert_ne!(
            scoped(
                json!({"priority": 1, "rule": "pcb_jog", "scope": {"net": "A"},
                          "params": {"jog_max_nm": 1}})
            ),
            none
        );
        // The project's and the organisation's thresholds, likewise, and
        // what they make mandatory: DRC's findings are of it.
        let mut q = p.clone();
        q.lint_board.mandatory.insert("pcb_jog".into());
        assert_ne!(rules_key(&q, &q.boards[&id]), none);
        let mut q = p.clone();
        q.lint_board.weights.insert("pcb_jog".into(), 9);
        assert_eq!(rules_key(&q, &q.boards[&id]), none);
    }

    /// ryueda 25.A: an edit's pours are filled under the last check's
    /// rules, kept while [`rules_key`] holds. Each input the rules are
    /// made of moves with a track in one write: the rules' file, a net's
    /// class and the board's own file. The pour under the track says what
    /// a rebuild says, and so does the edit after it, under held rules.
    #[test]
    fn an_edit_never_fills_a_pour_under_stale_rules() {
        use crate::board::shapes::tests::{a_net, placed_in};
        let with = |design: &[(String, String)], extra: &[(String, String)], layers: usize| {
            let refs: Vec<(&str, serde_json::Value)> = design
                .iter()
                .map(|(p, t)| (p.as_str(), serde_json::from_str(t).unwrap()))
                .collect();
            let (dir, p) = crate::netlist::tests::project(&refs);
            placed_in(dir, p, layers, &flashing_files(extra))
        };
        let (_d, p, id) = with(&[], &[], 4);
        let net = a_net(&p);
        let other =
            crate::board::occ::occurrences(&p, &p.boards[&id].board.item.as_ref().unwrap().design)
                .unwrap()
                .1
                .iter()
                .flat_map(|o| o.nets.values().cloned())
                .find(|n| *n != net && n.starts_with("rail:"))
                .expect("a rail beside the pour's net");
        let rail = other.strip_prefix("rail:").unwrap();
        let track = |y: i64| {
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"in2","net":"{other}","points":[[20000000,{y}],[24000000,{y}]],"width_nm":200000}}"#
                ),
            )
        };
        let rules = |json: &str| ("boards/b/rules.json".to_owned(), json.to_owned());
        let plain =
            r#"{"defaults":{"clearance_nm":300000},"format":1,"kind":"ryueda.board-rules"}"#;
        let classed = r#"{"classes":{"wide":{"clearance_nm":900000}},"defaults":{"clearance_nm":300000},"format":1,"kind":"ryueda.board-rules"}"#;
        let class = [
            (
                "classes/wide.json".to_owned(),
                r#"{"format":1,"kind":"ryueda.class","name":"Wide"}"#.to_owned(),
            ),
            (
                format!("rails/{rail}.json"),
                format!(
                    r#"{{"class":"wide","format":1,"kind":"ryueda.rail","name":"{}"}}"#,
                    rail.to_uppercase()
                ),
            ),
        ];
        type Step<'a> = (
            &'a str,
            &'a [(String, String)],
            Option<&'a str>,
            usize,
            Update,
        );
        let steps: Vec<Step> = vec![
            ("a track", &[], None, 4, Update::Edited),
            ("rules.json", &[], Some(plain), 4, Update::Rebuilt),
            ("held", &[], Some(plain), 4, Update::Edited),
            ("a class's rule", &[], Some(classed), 4, Update::Rebuilt),
            ("the net's class", &class, Some(classed), 4, Update::Rebuilt),
            ("held again", &class, Some(classed), 4, Update::Edited),
            (
                "the board's file",
                &class,
                Some(classed),
                6,
                Update::Rebuilt,
            ),
        ];
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut keep = Vec::new();
        let mut fills = Vec::new();
        for (i, (what, design, file, layers, how)) in steps.into_iter().enumerate() {
            let mut extra = vec![track(20_000_000 + 100_000 * i as i64)];
            extra.extend(file.map(rules));
            let (d2, p2, _) = with(design, &extra, layers);
            assert!(
                p2.boards[&id].rules.as_ref().is_none_or(|r| r.item.is_ok()),
                "{what}"
            );
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), how, "{what}");
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "{what}");
            let gap = live.check().shapes.pours[0].polygons.clone();
            assert_eq!(gap, fresh.shapes.pours[0].polygons, "{what}");
            fills.push(live.check().rules.clearance(Some(&other)).value);
            keep.push((d2, p2));
        }
        // The class did widen what the pour keeps, so a stale one shows.
        assert_eq!(fills[1..6], [300_000, 300_000, 300_000, 900_000, 900_000]);
    }

    /// ryueda 25.A: pads' places are kept by their position in the list,
    /// so a part taken off or put back, which shifts every pad after it,
    /// must look them up again: each place is a rebuild's.
    #[test]
    fn pads_places_follow_a_list_that_shifts() {
        let (_d, p, id) = placed();
        let net = crate::board::shapes::tests::a_net(&p);
        let track = (
            "boards/b/tracks/t1.json".to_owned(),
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[4000000,1000000]],"width_nm":250000}}"#
            ),
        );
        let occs: Vec<String> = p.boards[&id]
            .placements
            .iter()
            .map(|(k, _)| k.clone())
            .collect();
        assert!(occs.len() > 1);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let same = |live: &Live, p: &Project, what: &str| {
            let fresh = crate::board::drc::check(p, &p.boards[&id]).unwrap();
            let (a, b) = (&live.check().conn, &fresh.conn);
            assert_eq!(a.built.layout.points, b.built.layout.points, "{what}");
            assert_eq!(a.placed, b.placed, "{what}");
            assert_eq!(said(live.check()), said(&fresh), "{what}");
            a.placed.len()
        };
        let all = same(&live, &p, "as built");
        for occ in &occs {
            let (_d2, mut less, _) = placed_with(std::slice::from_ref(&track));
            less.boards.get_mut(&id).unwrap().placements.remove(occ);
            assert_eq!(
                live.update(&less, &less.boards[&id]).unwrap(),
                Update::Edited
            );
            assert!(same(&live, &less, occ) < all, "{occ}'s pads went");
            assert_eq!(live.update(&p, &p.boards[&id]).unwrap(), Update::Edited);
            assert_eq!(same(&live, &p, occ), all, "{occ}'s pads are back");
        }
    }

    #[test]
    fn an_edge_cut_that_changes_rebuilds_and_equals_a_rebuild() {
        use crate::board::shapes::tests::with_edge;
        let square = |h: i64| serde_json::json!({"type": "rect", "start": [-h, -h], "end": [h, h], "width_nm": 50_000});
        let (_d, mut p, id) = placed();
        with_edge(&mut p, square(200_000));
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let (_d2, mut p2, _) = placed();
        with_edge(&mut p2, square(1_500_000));
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Rebuilt);
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(said(live.check()), said(&fresh));
        assert_eq!(live.check().shapes.outline, fresh.shapes.outline);
    }

    #[test]
    fn an_updated_live_is_a_rebuild() {
        let (_d, p, id) = placed();
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        assert_eq!(live.update(&p, &p.boards[&id]).unwrap(), Update::Same);
        let net = crate::board::shapes::tests::a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[4000000,1000000]],"width_nm":250000}}"#
        );
        let (_d2, p2, _) = placed_with(&[("boards/b/tracks/t1.json".into(), track)]);
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(said(live.check()), said(&fresh));
        // And back.
        assert_eq!(live.update(&p, &p.boards[&id]).unwrap(), Update::Edited);
        assert_eq!(
            said(live.check()),
            said(&crate::board::drc::check(&p, &p.boards[&id]).unwrap())
        );
    }

    /// The files of a four-layer board whose vias leave unused copper out
    /// (ryueda 25.A), a pour on in2, and `extra`.
    fn flashing_files(extra: &[(String, String)]) -> Vec<(String, String)> {
        let (_d, p0, _) = placed();
        let net = crate::board::shapes::tests::a_net(&p0);
        let via = |vid: &str, x: i64| {
            (
                format!("boards/b/vias/{vid}.json"),
                format!(
                    r#"{{"at":[{x},1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{net}","unused":"remove_keep_ends"}}"#
                ),
            )
        };
        let mut pour =
            crate::board::pour::Pour::whole(&net, crate::board::file::CopperLayer::Inner(2));
        pour.clearance_nm = Some(200_000);
        let mut v = vec![
            via("v1", 4_000_000),
            via("v2", 12_000_000),
            (
                "boards/b/pours/p1.json".into(),
                crate::doc::to_string(&pour, crate::board::file::POUR_KIND, 1),
            ),
        ];
        v.extend(extra.iter().cloned());
        v
    }

    /// ryueda 25.A, #2055: a hole off a board that leaves unused copper
    /// out is edited in place, not assembled whole, and checks as a
    /// rebuild does.
    #[test]
    fn a_flashing_boards_write_off_copper_edits_in_place() {
        use crate::board::shapes::tests::placed_on;
        let (_d, p, id) = placed_on(4, &flashing_files(&[]));
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        assert!(flashing(&live.check().shapes));
        let hole = (
            "boards/b/holes/h1.json".to_owned(),
            r#"{"at":[-90000000,-90000000],"drill_nm":1000000,"format":1,"kind":"ryueda.hole"}"#
                .to_owned(),
        );
        let (_d2, p2, _) = placed_on(4, &flashing_files(&[hole]));
        let before = live.check().shapes.pours.clone();
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        // The edit path counts the pieces' spans; the whole path leaves none.
        assert!(live.spans.fits(&live.pieces), "edited in place");
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(said(live.check()), said(&fresh));
        // No pour reached: each kept whole, its regions the very same.
        let after = &live.check().shapes.pours;
        assert_eq!(after.len(), before.len());
        assert!(!before.is_empty());
        for (a, b) in after.iter().zip(&before) {
            assert!(Arc::ptr_eq(&a.grown, &b.grown), "{} kept", a.id);
            assert_eq!(a.regions.len(), b.regions.len());
            assert!(
                a.regions
                    .iter()
                    .zip(&b.regions)
                    .all(|(x, y)| Arc::ptr_eq(x, y))
            );
        }
    }

    /// ryueda 25.A: a keepout put on and moved over a pour refills it,
    /// as a rebuild fills it, though the edit keeps what it doesn't reach.
    #[test]
    fn a_moved_keepout_refills_the_pour_under_it() {
        use crate::board::shapes::tests::placed_on;
        let keepout = |x: i64| {
            (
                "boards/b/keepouts/k1.json".to_owned(),
                format!(
                    r#"{{"contour":{{"edges":[{{"to":[{},20000000],"type":"line"}},{{"to":[{},25000000],"type":"line"}},{{"to":[{x},25000000],"type":"line"}},{{"to":[{x},20000000],"type":"line"}}],"start":[{x},20000000]}},"format":1,"keeps":["pours"],"kind":"ryueda.keepout","layers":["in2"]}}"#,
                    x + 5_000_000,
                    x + 5_000_000,
                ),
            )
        };
        let (_d, p, id) = placed_on(4, &flashing_files(&[]));
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut last = live.check().shapes.pours.clone();
        for x in [20_000_000, 30_000_000] {
            let (_d2, p2, _) = placed_on(4, &flashing_files(&[keepout(x)]));
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh));
            let now = &live.check().shapes.pours;
            assert_eq!(now.len(), 1);
            assert_eq!(now[0].polygons, fresh.shapes.pours[0].polygons);
            assert_eq!(now[0].regions, fresh.shapes.pours[0].regions);
            assert_ne!(
                now[0].polygons, last[0].polygons,
                "the pour refilled at {x}"
            );
            last = now.clone();
        }
    }

    /// ryueda 25.A: a track of a via's net on an inner layer flashes the
    /// via's copper there; added, moved off and removed, the live check
    /// and the via's layers are a rebuild's after each step.
    #[test]
    fn a_track_that_flashes_a_via_checks_as_a_rebuild() {
        use crate::board::shapes::tests::{a_net, placed_on};
        let (_d0, p0, _) = placed();
        let net = a_net(&p0);
        let track = |x0: i64| {
            (
                "boards/b/tracks/t1.json".to_owned(),
                format!(
                    r#"{{"format":2,"kind":"ryueda.track","layer":"in1","net":"{net}","points":[[{x0},1000000],[{},1000000]],"width_nm":200000}}"#,
                    x0 + 2_000_000
                ),
            )
        };
        let (_d, p, id) = placed_on(4, &flashing_files(&[]));
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut keep = Vec::new();
        for (what, extra) in [
            ("on v1", vec![track(4_000_000)]),
            ("moved off", vec![track(6_000_000)]),
            ("back on", vec![track(4_000_000)]),
            ("removed", vec![]),
        ] {
            let (d2, p2, _) = placed_on(4, &flashing_files(&extra));
            live.update(&p2, &p2.boards[&id]).unwrap();
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "{what}");
            let layers = |s: &crate::board::shapes::BoardShapes| -> Vec<Vec<bool>> {
                s.vias
                    .iter()
                    .map(|v| v.layers.iter().map(Option::is_some).collect())
                    .collect()
            };
            assert_eq!(
                layers(&live.check().shapes),
                layers(&fresh.shapes),
                "{what}"
            );
            assert!(live.spans.fits(&live.pieces), "{what}: edited in place");
            keep.push((d2, p2));
        }
    }

    /// A via flash gave other layers, with no edit of its own, is its net's
    /// changed copper: board lint's net rules judge the net again
    /// (ryueda 16.H).
    #[test]
    fn a_reflashed_vias_net_is_dirty() {
        use crate::board::shapes::tests::placed_on;
        let (_d, p, id) = placed_on(4, &flashing_files(&[]));
        let live = Live::build(&p, &p.boards[&id]).unwrap();
        let via = &live.check().shapes.vias[0];
        let nets = |again: &[crate::board::shapes::Reflashed]| {
            let ps = &live.pieces;
            let built = &live.check().conn.built;
            dirty_of("b", built, ps, ps, again, Default::default()).nets
        };
        assert!(nets(&[]).is_empty());
        let again = crate::board::shapes::Reflashed {
            obj: crate::board::shapes::Obj::Via(via.id.clone()),
            reference: format!("b:via/{}", via.id),
            via: Some(via.id.clone()),
            pad: None,
            bounds: None,
        };
        assert_eq!(
            nets(&[again]),
            std::collections::BTreeSet::from([via.net.clone()])
        );
    }

    /// ryueda 25.A over 26.B: on a board whose through pads leave unused
    /// copper out, a part placed, flipped, its designator mirrored and
    /// not, and turned is a rebuild's after each edit: every layer's list,
    /// each pad's copper, where the pads land, and the findings.
    #[test]
    fn a_flipped_and_mirrored_part_on_a_flashing_board_checks_as_a_rebuild() {
        use crate::board::shapes::tests::placed_on;
        use crate::footprint::{PadKind, Unused};
        let flashing_pads = |p: &mut Project| {
            for lib in Arc::make_mut(&mut p.libraries).values_mut().flatten() {
                for f in lib.footprints.values_mut() {
                    for pad in f.item.as_mut().unwrap().pads.values_mut() {
                        pad.kind = PadKind::Through;
                        pad.drill = Some(crate::footprint::Drill::Round {
                            diameter_nm: 300_000,
                            offset: Default::default(),
                        });
                        pad.unused = Unused::Remove;
                    }
                }
            }
        };
        let (_d0, p0, id) = placed();
        let occ = p0.boards[&id].placements.keys().next().unwrap().clone();
        let path = format!(
            "boards/b/placements/{}.json",
            crate::board::file::placement_name(&occ)
        );
        let part = |side: &str, rot: i64, flag: &str| {
            Some(format!(
                r#"{{"at":[25000000,20000000],"fields":{{"reference":{{"at":[1000000,2000000]{flag}}}}},"format":2,"kind":"ryueda.placement","rotation_mdeg":{rot},"side":"{side}"}}"#
            ))
        };
        let board = |file: &Option<String>| {
            let extra: Vec<_> = file.iter().map(|t| (path.clone(), t.clone())).collect();
            let (d, mut p, _) = placed_on(4, &flashing_files(&extra));
            flashing_pads(&mut p);
            if file.is_none() {
                p.boards.get_mut(&id).unwrap().placements.remove(&occ);
            }
            (d, p)
        };
        let (_d, p) = board(&None);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut keep = Vec::new();
        let mut drawn = Vec::new();
        for (what, file) in [
            ("placed", part("top", 0, "")),
            ("mirrored", part("top", 0, r#","mirrored":true"#)),
            ("flipped", part("bottom", 0, r#","mirrored":true"#)),
            ("not mirrored", part("bottom", 0, r#","mirrored":false"#)),
            ("turned", part("bottom", 90_000, r#","mirrored":false"#)),
            ("flipped back", part("top", 90_000, r#","mirrored":true"#)),
            ("taken off", None),
            ("put back flipped", part("bottom", 0, "")),
        ] {
            let (d2, p2) = board(&file);
            assert_eq!(
                live.update(&p2, &p2.boards[&id]).unwrap(),
                Update::Edited,
                "{what}"
            );
            assert!(live.spans.fits(&live.pieces), "{what}: edited in place");
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            let (a, b) = (live.check(), &fresh);
            assert_eq!(said(a), said(b), "{what}");
            assert_eq!(a.shapes.layers, b.shapes.layers, "{what}");
            assert_eq!(
                format!("{:?}", a.shapes.pads),
                format!("{:?}", b.shapes.pads),
                "{what}"
            );
            assert_eq!(
                format!("{:?}", a.shapes.designators),
                format!("{:?}", b.shapes.designators),
                "{what}"
            );
            assert_eq!(a.conn.built.layout.points, b.conn.built.layout.points);
            assert_eq!(a.conn.placed, b.conn.placed, "{what}");
            let now = format!(
                "{:?}",
                a.shapes.designators.iter().find(|d| d.occurrence == occ)
            );
            assert_ne!(drawn.last(), Some(&now), "{what} draws otherwise");
            drawn.push(now);
            let off = a.shapes.flashed_off.len();
            assert!(off > 6, "{what}: the pads leave copper out ({off})");
            keep.push((d2, p2));
        }
    }

    /// The nets of the fixture's design, each once.
    fn nets_of(p: &Project) -> Vec<String> {
        let design = crate::netlist::one_design(p, None).unwrap();
        let nets: std::collections::BTreeSet<String> = crate::board::occ::occurrences(p, &design)
            .unwrap()
            .1
            .iter()
            .flat_map(|o| o.nets.values().cloned())
            .collect();
        nets.into_iter().collect()
    }

    /// A pour of `net` over the rect from `a` to `b` on `layer`.
    fn rect_pour(
        net: &str,
        layer: crate::board::file::CopperLayer,
        a: [i64; 2],
        b: [i64; 2],
        priority: i64,
    ) -> crate::board::pour::Pour {
        use crate::board::file::{Contour, Op};
        let mut p = crate::board::pour::Pour::whole(net, layer);
        p.whole = false;
        p.priority = priority;
        p.contour = Some(Contour {
            start: a,
            edges: vec![
                Op::Line { to: [b[0], a[1]] },
                Op::Line { to: b },
                Op::Line { to: [a[0], b[1]] },
                Op::Line { to: a },
            ],
        });
        p
    }

    fn pour_file(id: &str, p: &crate::board::pour::Pour) -> (String, String) {
        (
            format!("boards/b/pours/{id}.json"),
            crate::doc::to_string(p, crate::board::file::POUR_KIND, 1),
        )
    }

    /// Every fill, finding and layer list of `live` is a rebuild's.
    fn as_rebuilt(live: &Live, p: &Project, id: &crate::id::Id, what: &str) {
        let fresh = crate::board::drc::check(p, &p.boards[id]).unwrap();
        let (a, b) = (live.check(), &fresh);
        for (x, y) in a.shapes.pours.iter().zip(&b.shapes.pours) {
            assert_eq!(x.id, y.id, "{what}");
            assert!(x.polygons == y.polygons, "{what}: {}'s fill", x.id);
            assert_eq!(x.thermals, y.thermals, "{what}: {}'s spokes", x.id);
            assert_eq!(x, y, "{what}");
        }
        assert_eq!(a.shapes.pours.len(), b.shapes.pours.len(), "{what}");
        assert!(said(a) == said(b), "{what}: what the check says");
        assert_eq!(a.shapes.layers, b.shapes.layers, "{what}");
    }

    /// #2144's review: a pour that goes, moves to another layer, or
    /// changes its order, net or outline gives back what it cut from a
    /// lower pour, though no copper piece of the board changed.
    #[test]
    fn a_pour_changed_refills_the_pours_it_shaped() {
        use crate::board::file::CopperLayer::{Inner, Top};
        use crate::board::shapes::tests::placed_on;
        let (_d0, p0, id) = placed();
        let nets = nets_of(&p0);
        assert!(nets.len() > 1);
        const MM: i64 = 1_000_000;
        let plane = pour_file("p1", &{
            let mut p = crate::board::pour::Pour::whole(&nets[0], Inner(1));
            p.islands = crate::board::pour::Islands::Keep;
            p.priority = 1;
            p
        });
        let over = |net: &str, layer, w: i64, priority| {
            let mut p = rect_pour(
                net,
                layer,
                [30 * MM, 30 * MM],
                [(30 + w) * MM, 35 * MM],
                priority,
            );
            p.islands = crate::board::pour::Islands::Keep;
            pour_file("p2", &p)
        };
        let first = over(&nets[1], Inner(1), 5, 5);
        for (what, second) in [
            ("deleted", None),
            ("on another layer", Some(over(&nets[1], Top, 5, 5))),
            ("under the plane", Some(over(&nets[1], Inner(1), 5, 0))),
            ("of the plane's net", Some(over(&nets[0], Inner(1), 5, 5))),
            ("narrower", Some(over(&nets[1], Inner(1), 2, 5))),
        ] {
            let with: Vec<_> = std::iter::once(plane.clone()).chain(second).collect();
            let (_d, p, _) = placed_on(4, &[plane.clone(), first.clone()]);
            let (_d2, p2, _) = placed_on(4, &with);
            let mut live = Live::build(&p, &p.boards[&id]).unwrap();
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
            as_rebuilt(&live, &p2, &id, what);
            // And back again: a pour that comes cuts what it covers.
            assert_eq!(live.update(&p, &p.boards[&id]).unwrap(), Update::Edited);
            as_rebuilt(&live, &p, &id, &format!("{what}, and back"));
        }
    }

    /// #2664: openings follow a part class's members when only they change.
    #[test]
    fn openings_follow_an_edited_part_class() {
        use serde_json::json;
        let (_d0, p0, id) = placed();
        let first = Live::build(&p0, &p0.boards[&id]).unwrap();
        let mut parts: Vec<String> = (first.check().shapes.pads.iter())
            .filter_map(|x| Some(x.reference.split_once(':')?.1.split_once('/')?.0.to_owned()))
            .collect();
        parts.dedup();
        let with = |part: &str| {
            let rules = json!({"format": 3, "kind": "ryueda.board-rules",
                "part_classes": {"c": {"part": part}},
                "scoped": {"grow": {"priority": 1, "scope": {"part_class": "c"},
                    "set": {"mask": {"expansion_nm": 123_000}}}}});
            placed_with(&[("boards/b/rules.json".into(), rules.to_string())])
        };
        let (_d1, one, _) = with(&parts[0]);
        let (_d2, other, _) = with(&parts[1]);
        let mut live = Live::build(&one, &one.boards[&id]).unwrap();
        for (p, part) in [(&other, &parts[1]), (&one, &parts[0])] {
            live.update(p, &p.boards[&id]).unwrap();
            as_rebuilt(&live, p, &id, part);
            let mut opened: Vec<&str> = (live.check().shapes.pads.iter())
                .filter(|x| {
                    let mut by = x.openings.mask.iter().flatten();
                    by.any(|c| c.source == "rule:grow")
                })
                .filter_map(|x| Some(x.reference.split_once(':')?.1.split_once('/')?.0))
                .collect();
            opened.dedup();
            assert_eq!(opened, [part]);
        }
    }

    /// #2216: a pour is filled by the rooms its neighbours, its own vias
    /// and itself are in, so DRC finds nothing of its gaps; and a room
    /// moved over the others refills it as a rebuild does.
    #[test]
    fn a_fill_follows_the_rooms_its_rules_name() {
        use crate::board::file::CopperLayer::Bottom;
        use ryu_copper::measure::{self, Body, BodyOptions};
        use serde_json::json;
        const MM: i64 = 1_000_000;
        let (_d0, p0, id) = placed();
        let nets = nets_of(&p0);
        let via = |vid: &str, net: &str, x: i64| {
            let v = json!({"format": 1, "kind": "ryueda.via", "net": net,
                "at": [x * MM, 34 * MM], "drill_nm": 300_000, "diameter_nm": 600_000});
            (format!("boards/b/vias/{vid}.json"), v.to_string())
        };
        // A room over one half of the pour, or over all of it.
        let room = |x0: i64, x1: i64| {
            let to = |x: i64, y: i64| json!({"type": "line", "to": [x * MM, y * MM]});
            let edges = [to(x1, 26), to(x1, 42), to(x0, 42), to(x0, 26)];
            let v = json!({"format": 1, "kind": "ryueda.room", "parts": {"part": "none"},
                "contour": {"start": [x0 * MM, 26 * MM], "edges": edges}});
            ("boards/b/rooms/r.json".to_owned(), v.to_string())
        };
        let rules = |scope: &serde_json::Value, set: &serde_json::Value| {
            let v = json!({"format": 3, "kind": "ryueda.board-rules", "scoped":
                {"p": {"priority": 1, "scope": scope, "set": set}}});
            ("boards/b/rules.json".to_owned(), v.to_string())
        };
        let mut poured = rect_pour(&nets[0], Bottom, [28 * MM, 28 * MM], [42 * MM, 40 * MM], 0);
        poured.islands = crate::board::pour::Islands::Keep;
        let base = [
            pour_file("p1", &poured),
            via("v1", &nets[1], 30),
            via("v2", &nets[1], 40),
            via("own1", &nets[0], 33),
            via("own2", &nets[0], 37),
        ];
        // From each via's copper to the fill, where they don't touch.
        let gaps = |live: &Live| -> Vec<i64> {
            let s = &live.check().shapes;
            let fill = s.pours[0].polygons.body();
            (["v1", "v2", "own1", "own2"].iter())
                .map(|v| {
                    let v = s.vias.iter().find(|x| x.id.as_str() == *v).unwrap();
                    let v = Body::of_shape(&v.shape, &BodyOptions::default());
                    measure::distance(&v, &fill).unwrap().nm
                })
                .collect()
        };
        let quiet = |live: &Live, what: &str| {
            use crate::error::Code::{DrcClearance, DrcHoleClearance, RuleScopeUnreliable};
            let bad: Vec<_> = (live.check().findings.iter())
                .filter(|f| [DrcClearance, DrcHoleClearance, RuleScopeUnreliable].contains(&f.code))
                .collect();
            assert!(bad.is_empty(), "{what}: {bad:?}");
        };
        let inside = json!({"region": "r"});
        let touching = json!({"touching": "r"});
        let gap = json!({"clearance_nm": 1_500_000});
        // A setting, and the vias (of the room's half, first) it holds off.
        for (scope, set, off) in [
            (&inside, &gap, 0),
            (
                &touching,
                &json!({"clearance_by": {"pour/via": 1_500_000}}),
                0,
            ),
            (&inside, &json!({"hole_clearance_nm": 1_650_000}), 0),
            (
                &inside,
                &json!({"connect": {"style": "none", "gap_nm": 1_500_000}}),
                2,
            ),
        ] {
            let with = |r: (String, String)| {
                let scope = json!({"all": [{"kind": if set.get("hole_clearance_nm").is_some() {
                    "hole"
                } else {
                    "via"
                }}, scope]});
                placed_with(&[&base[..], &[r, rules(&scope, set)]].concat())
            };
            let (_d, left, _) = with(room(26, 35));
            let (_d2, right, _) = with(room(35, 44));
            let mut live = Live::build(&left, &left.boards[&id]).unwrap();
            for (p, i) in [(None, 0), (Some(&right), 1), (Some(&left), 0)] {
                let what = format!("{set} by {scope}, the room over {i}");
                if let Some(p) = p {
                    live.update(p, &p.boards[&id]).unwrap();
                    as_rebuilt(&live, p, &id, &what);
                }
                let g = gaps(&live);
                let (held, not) = (g[off + i], g[off + 1 - i]);
                assert!((1_500_000..1_505_000).contains(&held), "{what}: {g:?}");
                assert!(not < 1_000_000, "{what}: {g:?}");
                quiet(&live, &what);
            }
        }
        // The pour's own rooms, by the outline it is filled in: inside one,
        // it holds everything off; half inside, nothing.
        let scope = json!({"all": [{"kind": "pour"}, inside]});
        for (x1, held) in [(44, true), (35, false)] {
            let files = [&base[..], &[room(26, x1), rules(&scope, &gap)]].concat();
            let (_d, p, _) = placed_with(&files);
            let live = Live::build(&p, &p.boards[&id]).unwrap();
            let g = gaps(&live);
            assert!(g[..2].iter().all(|g| (*g >= 1_500_000) == held), "{g:?}");
            quiet(&live, "the pour's own");
        }
    }

    /// #2216: openings follow the rooms their rules name, and move with a
    /// room as a rebuild does.
    #[test]
    fn openings_follow_the_rooms_their_rules_name() {
        use crate::board::rules::ViaMask;
        use serde_json::json;
        const MM: i64 = 1_000_000;
        let (_d0, p0, id) = placed();
        let nets = nets_of(&p0);
        let first = Live::build(&p0, &p0.boards[&id]).unwrap();
        let pads = first.check().shapes.pads.clone();
        let far = |x: &&crate::board::shapes::PadInfo| {
            let d = (x.at.x - pads[0].at.x).abs() + (x.at.y - pads[0].at.y).abs();
            d > 6 * MM && x.occurrence != pads[0].occurrence
        };
        let ends = [&pads[0], pads.iter().find(far).unwrap()];
        // A room round one pad and the via beside it, 2 mm each way.
        let room = |i: usize| {
            let (x, y, g) = (ends[i].at.x, ends[i].at.y, 2 * MM);
            let to = |x: i64, y: i64| json!({"type": "line", "to": [x, y]});
            let edges = [
                to(x + g, y - g),
                to(x + g, y + g),
                to(x - g, y + g),
                to(x - g, y - g),
            ];
            let v = json!({"format": 1, "kind": "ryueda.room", "parts": {"part": "none"},
                "contour": {"start": [x - g, y - g], "edges": edges}});
            ("boards/b/rooms/r.json".to_owned(), v.to_string())
        };
        let via = |i: usize| {
            let at = [ends[i].at.x, ends[i].at.y + 3 * MM / 2];
            let v = json!({"format": 1, "kind": "ryueda.via", "net": nets[0],
                "at": at, "drill_nm": 300_000, "diameter_nm": 600_000});
            (format!("boards/b/vias/v{i}.json"), v.to_string())
        };
        let hole = |i: usize| {
            let at = [ends[i].at.x, ends[i].at.y - 3 * MM / 2];
            let v = json!({"format": 1, "kind": "ryueda.hole", "at": at,
                "drill_nm": 300_000, "pad_nm": 600_000, "plated": true});
            (format!("boards/b/holes/h{i}.json"), v.to_string())
        };
        let rules = json!({"format": 3, "kind": "ryueda.board-rules", "scoped": {
            "in": {"priority": 1, "scope": {"region": "r"}, "set": {
                "mask": {"expansion_nm": 123_000}, "paste": {"margin_nm": -77_000},
                "via_mask": "untented"}},
        }});
        let with = |i: usize| {
            let rules = ("boards/b/rules.json".to_owned(), rules.to_string());
            placed_with(&[via(0), via(1), hole(0), hole(1), room(i), rules])
        };
        let (_d, one, _) = with(0);
        let (_d2, other, _) = with(1);
        let mut live = Live::build(&one, &one.boards[&id]).unwrap();
        for (p, i) in [(None, 0), (Some(&other), 1), (Some(&one), 0)] {
            let what = format!("the room round {i}");
            if let Some(p) = p {
                live.update(p, &p.boards[&id]).unwrap();
                as_rebuilt(&live, p, &id, &what);
            }
            let s = &live.check().shapes;
            for k in [0, 1] {
                let by = |x: &Option<crate::board::opening::Change>, nm: i64| {
                    x.as_ref()
                        .is_some_and(|c| c.change_nm == nm && c.source == "rule:in")
                };
                let pad = (s.pads.iter())
                    .find(|x| x.reference == ends[k].reference)
                    .unwrap();
                let side = usize::from(!pad.top);
                assert_eq!(by(&pad.openings.mask[side], 123_000), k == i, "{what}");
                if pad.openings.paste[side].is_some() {
                    assert_eq!(by(&pad.openings.paste[side], -77_000), k == i, "{what}");
                }
                let ring = (s.pads.iter())
                    .find(|x| x.reference == format!("b:hole/h{k}"))
                    .unwrap();
                assert_eq!(by(&ring.openings.mask[0], 123_000), k == i, "{what}");
                let via = (s.vias.iter())
                    .find(|v| v.id.as_str() == format!("v{k}"))
                    .unwrap();
                assert_eq!(via.mask == ViaMask::Untented, k == i, "{what}");
                let opened = s.layers["mask.top"]
                    .iter()
                    .any(|(o, _)| *o == format!("b:via/v{k}"));
                assert_eq!(opened, k == i, "{what}");
            }
            let warned = crate::error::Code::RuleScopeUnreliable;
            assert!(live.check().findings.iter().all(|f| f.code != warned));
        }
        // A through hole's ring is on both sides, so a room of either has it.
        for side in ["top", "bottom"] {
            let (path, text) = room(0);
            let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
            v["sides"] = json!([side]);
            let rules = ("boards/b/rules.json".to_owned(), rules.to_string());
            let (_d, p, _) = placed_with(&[hole(0), (path, v.to_string()), rules]);
            let live = Live::build(&p, &p.boards[&id]).unwrap();
            let pads = &live.check().shapes.pads;
            let ring = pads.iter().find(|x| x.reference == "b:hole/h0").unwrap();
            let by = ring.openings.mask[0].as_ref().map(|c| c.source.as_str());
            assert_eq!(by, Some("rule:in"), "a room of the {side}");
        }
    }

    /// #2209, #2210: who lies in a pour is carried over an edit, and is
    /// what a rebuild says: a pour shrunk, grown, gone, of another net or
    /// on another layer, and a track or via that moves, goes or comes.
    /// The carried answers are held to a rebuild's in every debug check
    /// (`check_edit`); here in release too.
    #[test]
    fn who_is_in_a_pour_is_carried_as_a_rebuild_says() {
        use crate::board::file::CopperLayer::{Bottom, Top};
        const MM: i64 = 1_000_000;
        let (_d0, p0, id) = placed();
        let nets = nets_of(&p0);
        assert!(nets.len() > 1);
        let rules = (
            "boards/b/rules.json".to_owned(),
            r#"{"format":3,"kind":"ryueda.board-rules","scoped":{"p":{"priority":1,"scope":{"in_pour":true},"set":{"corners":{"style":"45"}}}}}"#.to_owned(),
        );
        // Over a tile seam (at 32 mm), and well inside one tile.
        let track = |id: &str, x: i64, y: i64| {
            (
                format!("boards/b/tracks/{id}.json"),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"bottom","net":"{}","points":[[{},{}],[{},{}]],"width_nm":200000}}"#,
                    nets[0],
                    x * MM,
                    y * MM,
                    (x + 2) * MM,
                    y * MM
                ),
            )
        };
        let via = |x: i64| {
            (
                "boards/b/vias/v1.json".to_owned(),
                format!(
                    r#"{{"at":[{},{}],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{}"}}"#,
                    x * MM,
                    37 * MM,
                    nets[0]
                ),
            )
        };
        let pour = |net: &str, layer, w: i64| {
            let mut p = rect_pour(net, layer, [28 * MM, 28 * MM], [(28 + w) * MM, 40 * MM], 0);
            p.islands = crate::board::pour::Islands::Keep;
            pour_file("p1", &p)
        };
        let (seam, one, v) = (track("t1", 31, 30), track("t2", 34, 33), via(36));
        let base = [seam.clone(), one.clone(), v.clone()];
        let all: &[&str] = &["b:track/t1", "b:track/t2", "b:via/v1"];
        let whole = pour(&nets[0], Bottom, 12);
        let with = |files: &[(String, String)]| {
            let mut f = vec![rules.clone()];
            f.extend_from_slice(files);
            placed_with(&f)
        };
        let of = |p: (String, String)| [&base[..], &[p]].concat();
        let (_d, first, _) = with(&of(whole.clone()));
        for (what, files, want) in [
            ("shrunk", of(pour(&nets[0], Bottom, 5)), &all[..0]),
            ("less", of(pour(&nets[0], Bottom, 7)), &["b:track/t1"][..]),
            ("grown", of(pour(&nets[0], Bottom, 14)), all),
            ("gone", base.to_vec(), &[][..]),
            ("of another net", of(pour(&nets[1], Bottom, 12)), &[][..]),
            (
                "on another layer",
                of(pour(&nets[0], Top, 12)),
                &["b:via/v1"][..],
            ),
            (
                "a track moved out, one gone, the via moved out",
                vec![track("t1", 39, 30), via(44), whole.clone()],
                &[][..],
            ),
            (
                "a track more",
                [&of(whole.clone())[..], &[track("t3", 31, 31)]].concat(),
                &["b:track/t1", "b:track/t2", "b:track/t3", "b:via/v1"][..],
            ),
        ] {
            let (_d2, then, _) = with(&files);
            let mut live = Live::build(&first, &first.boards[&id]).unwrap();
            let mine = |l: &Live| -> Vec<String> {
                let f = &l.check().rules.facts;
                assert!(f.asks_in_pour);
                f.in_pour
                    .iter()
                    .filter(|r| r.contains(":track/") || r.contains(":via/"))
                    .cloned()
                    .collect()
            };
            assert_eq!(mine(&live), all, "at first");
            for (p, want, what) in [
                (&then, want, what.to_owned()),
                (&first, all, format!("{what}, and back")),
            ] {
                assert_eq!(
                    live.update(p, &p.boards[&id]).unwrap(),
                    Update::Edited,
                    "{what}"
                );
                assert_eq!(mine(&live), want, "{what}");
                let fresh = crate::board::drc::check(p, &p.boards[&id]).unwrap();
                assert_eq!(live.check().rules.facts, fresh.rules.facts, "{what}");
            }
        }
    }

    /// `b` with only the parts `keep` keeps placed.
    fn only(b: &mut BoardFiles, keep: impl Fn(&str) -> bool) {
        let off: Vec<String> = b.placements.keys().filter(|k| !keep(k)).cloned().collect();
        for k in off {
            b.placements.remove(&k);
        }
    }

    /// Every pad of every footprint in `p` given `f`.
    fn each_pad(p: &mut Project, f: impl Fn(&mut crate::footprint::Pad)) {
        for lib in Arc::make_mut(&mut p.libraries).values_mut().flatten() {
            for fp in lib.footprints.values_mut() {
                for pad in fp.item.as_mut().unwrap().pads.values_mut() {
                    f(pad);
                }
            }
        }
    }

    /// #2144's review: a part whose pads' own thermal gap is wide gives
    /// back what it cut from a pour well past the board's own gaps when
    /// it goes, wherever it stood by the pour's edge.
    #[test]
    fn a_part_of_a_wide_thermal_gap_taken_off_gives_its_cut_back() {
        use crate::board::file::CopperLayer::Top;
        use crate::board::shapes::tests::placed_on;
        const MM: i64 = 1_000_000;
        let (_d0, p0, id) = placed();
        let occ = p0.boards[&id].placements.keys().next().unwrap().clone();
        for net in nets_of(&p0) {
            for x in [21_400_000, 21_700_000, 23_000_000] {
                let pour = pour_file(
                    "p1",
                    &rect_pour(&net, Top, [25 * MM, 25 * MM], [40 * MM, 40 * MM], 0),
                );
                let part = (
                    format!(
                        "boards/b/placements/{}.json",
                        crate::board::file::placement_name(&occ)
                    ),
                    format!(
                        r#"{{"at":[{x},32000000],"format":1,"kind":"ryueda.placement","rotation_mdeg":0,"side":"top"}}"#
                    ),
                );
                let board = |on: bool| {
                    let (d, mut p, _) = placed_on(4, &[pour.clone(), part.clone()]);
                    each_pad(&mut p, |pad| {
                        pad.thermal = Some(crate::footprint::Thermal {
                            gap_nm: 3 * MM,
                            spoke_nm: 300_000,
                            angle_mdeg: None,
                        });
                    });
                    // The other parts' gaps would widen the bound: off.
                    let b = p.boards.get_mut(&id).unwrap();
                    only(b, |k| on && k == occ);
                    (d, p)
                };
                let (_d, p) = board(true);
                let (_d2, p2) = board(false);
                let mut live = Live::build(&p, &p.boards[&id]).unwrap();
                live.update(&p2, &p2.boards[&id]).unwrap();
                as_rebuilt(&live, &p2, &id, &format!("{net} at {x}: off"));
                live.update(&p, &p.boards[&id]).unwrap();
                as_rebuilt(&live, &p, &id, &format!("{net} at {x}: back"));
            }
        }
    }

    /// A pad's spoke starts at its centre and is judged whole, so copper
    /// at a large pad's far end blocks a spoke of a pour a long way off.
    #[test]
    fn copper_far_along_a_large_pads_spoke_refills_its_pour() {
        use crate::board::file::CopperLayer::Top;
        use crate::board::shapes::tests::placed_on;
        const MM: i64 = 1_000_000;
        let (_d0, p0, id) = placed();
        let occ = p0.boards[&id].placements.keys().next().unwrap().clone();
        let nets = nets_of(&p0);
        for net in &nets {
            let other = nets.iter().find(|x| *x != net).unwrap();
            let pour = pour_file(
                "p1",
                &rect_pour(net, Top, [25 * MM, 5 * MM], [45 * MM, 45 * MM], 0),
            );
            let part = (
                format!(
                    "boards/b/placements/{}.json",
                    crate::board::file::placement_name(&occ)
                ),
                r#"{"at":[19800000,32000000],"format":1,"kind":"ryueda.placement","rotation_mdeg":0,"side":"top"}"#
                    .to_owned(),
            );
            let track = |x: i64| {
                (
                    "boards/b/tracks/t1.json".to_owned(),
                    format!(
                        r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{other}","points":[[{x},30000000],[{x},34000000]],"width_nm":200000}}"#
                    ),
                )
            };
            let board = |extra: Vec<(String, String)>| {
                let files: Vec<_> = [pour.clone(), part.clone()]
                    .into_iter()
                    .chain(extra)
                    .collect();
                let (d, mut p, _) = placed_on(4, &files);
                each_pad(&mut p, |pad| {
                    pad.size = [10 * MM, 2 * MM];
                    pad.at = [0, 0];
                });
                only(p.boards.get_mut(&id).unwrap(), |k| k == occ);
                (d, p)
            };
            for x in [20_000_000, 21_000_000, 22_000_000] {
                let (_d, p) = board(vec![]);
                let (_d2, p2) = board(vec![track(x)]);
                let mut live = Live::build(&p, &p.boards[&id]).unwrap();
                live.update(&p2, &p2.boards[&id]).unwrap();
                as_rebuilt(&live, &p2, &id, &format!("{net}: a track at {x}"));
                live.update(&p, &p.boards[&id]).unwrap();
                as_rebuilt(&live, &p, &id, &format!("{net}: no track at {x}"));
            }
        }
    }

    /// Seeded edits of all that shapes a pour: pours added, deleted, moved
    /// between layers, re-ordered, re-netted, re-drawn and re-connected;
    /// parts placed, flipped, mirrored, turned and taken off; every pad's
    /// own thermal, size and connection; tracks, vias (some leaving unused
    /// copper out), holes, keepouts and rules. After each, every fill,
    /// finding and layer list is a rebuild's (#2144's review).
    #[test]
    fn seeded_edits_of_what_shapes_a_pour_fill_as_a_rebuild() {
        // The seeds that found a fault of their own first, whatever the
        // count: pads and vias with no copper left (16, 66, 68, 383, 391,
        // 450), a pad's gap by its tile (14), items a hole recut (29, 92,
        // 618, 652).
        let pinned = [66, 68, 383, 391, 450, 618, 652];
        let first = if cfg!(debug_assertions) { 17 } else { 120 };
        // The first seeds again with copper drawings edited too (ryueda
        // 25.B), so the boards the seeds above make stay as they were.
        let drawn = if cfg!(debug_assertions) { 8 } else { 60 };
        let seeds: Vec<(u64, bool)> = (0..first)
            .chain(pinned.into_iter().filter(|s| *s >= first))
            .map(|s| (s, false))
            .chain((0..drawn).map(|s| (s, true)))
            .collect();
        // Each seed apart, so the failures of all are told at once.
        use rayon::prelude::*;
        let runs: Vec<std::result::Result<PourRun, String>> = seeds
            .par_iter()
            .map(|&(seed, draws)| {
                std::panic::catch_unwind(|| pour_run(seed, draws)).map_err(|e| {
                    e.downcast_ref::<String>()
                        .map_or_else(|| "?".to_owned(), |s| s.lines().next().unwrap_or("").into())
                })
            })
            .collect();
        let failed: Vec<&String> = runs.iter().filter_map(|r| r.as_ref().err()).collect();
        assert!(
            failed.is_empty(),
            "{} of {} seeds: {failed:#?}",
            failed.len(),
            seeds.len()
        );
        let mut all = PourRun::default();
        for r in runs.into_iter().flatten() {
            all.kept += r.kept;
            all.holes += r.holes;
            all.drawings += r.drawings;
            all.edited += r.edited;
            for (k, n) in r.kinds {
                *all.kinds.entry(k).or_insert(0) += n;
            }
        }
        println!("{all:?}");
        // The property is of kept fills under every kind of edit.
        assert!(all.kept > seeds.len(), "{all:?}");
        assert!(all.holes > seeds.len(), "{all:?}");
        assert!(all.drawings > drawn as usize, "{all:?}");
        assert_eq!(all.kinds.len(), POUR_EDITS as usize, "{all:?}");
        assert!(all.kinds.values().all(|n| *n > 0), "{all:?}");
    }

    /// ryueda 25.B (#2053): a copper drawing added, moved onto a pour,
    /// onto a part's pad, off again and taken away: each time the check
    /// is a rebuild's, edited in place.
    #[test]
    fn copper_drawings_live_equal_a_rebuild() {
        use crate::board::file::CopperLayer::Top;
        const MM: i64 = 1_000_000;
        let (_d0, p0, id) = placed();
        let net = crate::board::shapes::tests::a_net(&p0);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        let pad = base
            .shapes
            .pads
            .iter()
            .find(|x| x.top && x.net.is_some())
            .unwrap();
        let pour = pour_file(
            "p1",
            &rect_pour(&net, Top, [20 * MM, 20 * MM], [35 * MM, 35 * MM], 0),
        );
        let track = (
            "boards/b/tracks/t1.json".to_owned(),
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[5000000,40000000],[15000000,40000000]],"width_nm":250000}}"#
            ),
        );
        let line = |layer: &str, x: i64, y: i64| {
            vec![(
                "boards/b/drawings/d1.json".to_owned(),
                format!(
                    r#"{{"end":[{},{y}],"format":1,"kind":"ryueda.board-drawing","layer":"{layer}","start":[{x},{y}],"type":"line","width_nm":300000}}"#,
                    x + 2 * MM
                ),
            )]
        };
        let with = |d: Vec<(String, String)>| {
            let files: Vec<_> = [pour.clone(), track.clone()].into_iter().chain(d).collect();
            crate::board::shapes::tests::placed_with(&files)
        };
        let (_d, p, _) = with(Vec::new());
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        for (what, d) in [
            (
                "beside a track",
                line("copper.top", 8 * MM, 40 * MM + 300_000),
            ),
            ("on the pour", line("copper.top", 25 * MM, 25 * MM)),
            ("across a pad", line("copper.top", pad.at.x, pad.at.y)),
            ("on the other side", line("copper.bottom", 25 * MM, 25 * MM)),
            ("on silk", line("silk.top", 25 * MM, 25 * MM)),
            ("on the pour again", line("copper.top", 25 * MM, 25 * MM)),
            ("taken away", Vec::new()),
        ] {
            let (_d, p, _) = with(d);
            let how = live.update(&p, &p.boards[&id]).unwrap();
            assert_eq!(how, Update::Edited, "{what}");
            as_rebuilt(&live, &p, &id, what);
            let near = live.check().findings.iter().any(|f| {
                f.code == crate::error::Code::DrcClearance
                    && f.refs == ["b:drawing/d1", "b:track/t1"]
            });
            assert_eq!(near, what == "beside a track", "{what}");
        }
    }

    /// How [`pour_run`] went: the pours kept whole, the edits made in
    /// place, and those by kind.
    #[derive(Debug, Default)]
    struct PourRun {
        kept: usize,
        /// The holes standing, summed over the steps.
        holes: usize,
        /// The copper drawings standing, summed likewise.
        drawings: usize,
        edited: usize,
        kinds: std::collections::BTreeMap<u64, usize>,
    }

    const POUR_EDITS: u64 = 16;

    fn pour_run(seed: u64, draws: bool) -> PourRun {
        use crate::board::file::CopperLayer;
        use crate::board::pour::{Connect, Islands, Pour};
        use crate::board::shapes::tests::placed_on;
        use crate::footprint::{PadKind, Unused, ZoneConnect};
        use std::collections::BTreeMap;
        const MM: i64 = 1_000_000;
        /// What the footprints' pads are given.
        #[derive(Clone, Default)]
        struct Pads {
            thermal: Option<(i64, i64)>,
            size: Option<[i64; 2]>,
            connect: Option<ZoneConnect>,
            through: bool,
        }
        #[derive(Clone)]
        struct State {
            pours: BTreeMap<String, Pour>,
            files: BTreeMap<String, String>,
            off: std::collections::BTreeSet<String>,
            pads: Pads,
        }
        let (_d0, p0, id) = placed();
        let nets = nets_of(&p0);
        let occs: Vec<String> = p0.boards[&id].placements.keys().cloned().collect();
        let mut g = ryu_board::testing::Lcg::new(seed);
        let mut holes = ryu_board::testing::Lcg::new(seed ^ 0x686f_6c65);
        let mut art = ryu_board::testing::Lcg::new(seed ^ 0x6472_6177);
        let layer = |g: &mut ryu_board::testing::Lcg| match g.range(0, 5) {
            0 => CopperLayer::Top,
            1 => CopperLayer::Bottom,
            2 => CopperLayer::Inner(2),
            _ => CopperLayer::Inner(1),
        };
        let net = |g: &mut ryu_board::testing::Lcg| {
            nets[g.range(0, nets.len() as i64 - 1) as usize].clone()
        };
        let redraw = |g: &mut ryu_board::testing::Lcg, p: &mut Pour| {
            if g.range(0, 5) == 0 {
                p.whole = true;
                p.contour = None;
                return;
            }
            let a = [g.range(0, 40) * MM, g.range(0, 40) * MM];
            let b = [a[0] + g.range(2, 20) * MM, a[1] + g.range(2, 20) * MM];
            let r = rect_pour(&p.net, p.layer, a, b, p.priority);
            p.whole = false;
            p.contour = r.contour;
        };
        let new_pour = |g: &mut ryu_board::testing::Lcg| {
            let mut p = Pour::whole(&net(g), layer(g));
            p.priority = g.range(0, 3);
            if g.coin() {
                p.islands = Islands::Keep;
            }
            redraw(g, &mut p);
            p
        };
        let place = |g: &mut ryu_board::testing::Lcg| {
            format!(
                r#"{{"at":[{},{}],"fields":{{"reference":{{"at":[0,1000000],"mirrored":{}}}}},"format":3,"kind":"ryueda.placement","rotation_mdeg":{},"side":"{}"}}"#,
                g.range(4, 90) * MM / 2,
                g.range(4, 90) * MM / 2,
                g.coin(),
                [0, 45_000, 90_000, 180_000][g.range(0, 3) as usize],
                ["top", "bottom"][g.range(0, 1) as usize],
            )
        };
        let track = |g: &mut ryu_board::testing::Lcg| {
            let (x, y) = (g.range(1, 90) * MM / 2, g.range(1, 90) * MM / 2);
            let l = serde_json::to_string(&layer(g)).unwrap();
            format!(
                r#"{{"format":2,"kind":"ryueda.track","layer":{l},"net":"{}","points":[[{x},{y}],[{},{}]],"width_nm":200000}}"#,
                net(g),
                x + g.range(-6, 6) * MM + 1,
                y + g.range(-6, 6) * MM,
            )
        };
        let via = |g: &mut ryu_board::testing::Lcg| {
            format!(
                r#"{{"at":[{},{}],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{}","unused":"{}"}}"#,
                g.range(1, 90) * MM / 2,
                g.range(1, 90) * MM / 2,
                net(g),
                ["keep", "remove", "remove_keep_ends"][g.range(0, 2) as usize],
            )
        };
        let mut st = State {
            pours: (0..5)
                .map(|k| (format!("p{k}"), new_pour(&mut g)))
                .collect(),
            files: BTreeMap::new(),
            off: Default::default(),
            pads: Pads::default(),
        };
        for k in 0..8 {
            st.files
                .insert(format!("boards/b/tracks/t{k}.json"), track(&mut g));
            st.files
                .insert(format!("boards/b/vias/v{k}.json"), via(&mut g));
        }
        for o in &occs {
            let path = format!(
                "boards/b/placements/{}.json",
                crate::board::file::placement_name(o)
            );
            st.files.insert(path, place(&mut g));
        }
        let board = |st: &State| {
            let mut files: Vec<(String, String)> = st
                .files
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            files.extend(st.pours.iter().map(|(k, p)| pour_file(k, p)));
            let (d, mut p, _) = placed_on(4, &files);
            each_pad(&mut p, |pad| {
                if let Some((gap_nm, spoke_nm)) = st.pads.thermal {
                    pad.thermal = Some(crate::footprint::Thermal {
                        spoke_nm,
                        gap_nm,
                        angle_mdeg: None,
                    });
                }
                if let Some(size) = st.pads.size {
                    pad.size = size;
                }
                if st.pads.through {
                    pad.kind = PadKind::Through;
                    pad.drill = Some(crate::footprint::Drill::Round {
                        diameter_nm: 300_000,
                        offset: Default::default(),
                    });
                    pad.unused = Unused::Remove;
                }
                pad.margins.zone_connect = st.pads.connect;
            });
            let b = p.boards.get_mut(&id).unwrap();
            only(b, |k| !st.off.contains(k));
            (d, p)
        };
        let mut run = PourRun::default();
        let (mut drilled, mut drawn) = (0, 0);
        let (mut _d, p) = board(&st);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        for step in 0..14 {
            let mut done = Vec::new();
            for _ in 0..g.range(1, 2) {
                let kind = g.range(0, POUR_EDITS as i64 - 1) as u64;
                done.push(kind);
                let some = (!st.pours.is_empty()).then(|| {
                    let k = g.range(0, st.pours.len() as i64 - 1) as usize;
                    st.pours.keys().nth(k).unwrap().clone()
                });
                match (kind, some) {
                    (0, _) | (1..=7, None) => {
                        st.pours.insert(format!("n{step}"), new_pour(&mut g));
                    }
                    (1 | 2, Some(k)) => {
                        st.pours.remove(&k);
                    }
                    (3, Some(k)) => st.pours.get_mut(&k).unwrap().layer = layer(&mut g),
                    (4, Some(k)) => st.pours.get_mut(&k).unwrap().priority = g.range(0, 6),
                    (5, Some(k)) => st.pours.get_mut(&k).unwrap().net = net(&mut g),
                    (6, Some(k)) => redraw(&mut g, st.pours.get_mut(&k).unwrap()),
                    (7, Some(k)) => {
                        let p = st.pours.get_mut(&k).unwrap();
                        p.connect = [Connect::Thermal, Connect::Solid, Connect::None]
                            [g.range(0, 2) as usize];
                        p.clearance_nm =
                            [None, Some(200_000), Some(800_000)][g.range(0, 2) as usize];
                        p.spoke_angle = [None, Some(45)][g.range(0, 1) as usize];
                    }
                    (8, _) => {
                        let o = &occs[g.range(0, occs.len() as i64 - 1) as usize];
                        if !st.off.remove(o) {
                            st.off.insert(o.clone());
                        }
                    }
                    (9, _) => {
                        let o = &occs[g.range(0, occs.len() as i64 - 1) as usize];
                        let path = format!(
                            "boards/b/placements/{}.json",
                            crate::board::file::placement_name(o)
                        );
                        st.files.insert(path, place(&mut g));
                    }
                    (10, _) => {
                        st.pads.thermal = [None, Some((3 * MM, 300_000)), Some((MM, 500_000))]
                            [g.range(0, 2) as usize];
                    }
                    (11, _) => {
                        st.pads.size =
                            [None, Some([8 * MM, MM]), Some([MM, 5 * MM])][g.range(0, 2) as usize];
                        st.pads.connect = [
                            None,
                            Some(ZoneConnect::None),
                            Some(ZoneConnect::Solid),
                            Some(ZoneConnect::Thermal),
                        ][g.range(0, 3) as usize];
                        st.pads.through = g.coin();
                    }
                    (12, _) => {
                        let path = format!("boards/b/tracks/t{}.json", g.range(0, 7));
                        if st.files.remove(&path).is_none() || g.coin() {
                            st.files.insert(path, track(&mut g));
                        }
                    }
                    (13, _) => {
                        let path = format!("boards/b/vias/v{}.json", g.range(0, 7));
                        if st.files.remove(&path).is_none() || g.coin() {
                            st.files.insert(path, via(&mut g));
                        }
                    }
                    (14, _) => {
                        let path = format!("boards/b/keepouts/k{}.json", g.range(0, 1));
                        if st.files.remove(&path).is_none() {
                            let (x, y) = (g.range(1, 40) * MM, g.range(1, 40) * MM);
                            let to =
                                |x: i64, y: i64| format!(r#"{{"to":[{x},{y}],"type":"line"}}"#);
                            let (u, v) = (x + g.range(1, 8) * MM, y + g.range(1, 8) * MM);
                            st.files.insert(
                                path,
                                format!(
                                    r#"{{"contour":{{"edges":[{},{},{},{}],"start":[{x},{y}]}},"format":1,"keeps":["pours"],"kind":"ryueda.keepout","layers":["in1","top"]}}"#,
                                    to(u, y), to(u, v), to(x, v), to(x, y),
                                ),
                            );
                        }
                    }
                    _ => {
                        let path = "boards/b/rules.json".to_owned();
                        if g.coin() {
                            st.files.remove(&path);
                        } else {
                            let c = [150_000, 400_000, 1_200_000][g.range(0, 2) as usize];
                            st.files.insert(
                                path,
                                format!(
                                    r#"{{"defaults":{{"clearance_nm":{c}}},"format":1,"kind":"ryueda.board-rules"}}"#
                                ),
                            );
                        }
                    }
                }
            }
            // A hole drilled, moved or filled in, on a stream of its own so
            // the edits above are the same with it.
            if holes.range(0, 2) == 0 {
                let path = format!("boards/b/holes/h{}.json", holes.range(0, 2));
                if st.files.remove(&path).is_none() || holes.coin() {
                    let (x, y) = (holes.range(1, 90) * MM / 2, holes.range(1, 90) * MM / 2);
                    let plated = if holes.coin() {
                        r#","pad_nm":3300000,"plated":true"#
                    } else {
                        ""
                    };
                    st.files.insert(
                        path,
                        format!(
                            r#"{{"at":[{x},{y}],"drill_nm":2000000,"format":3,"kind":"ryueda.hole"{plated}}}"#
                        ),
                    );
                }
            }
            // A copper drawing drawn, moved or taken away, likewise.
            if draws && art.range(0, 2) > 0 {
                let path = format!("boards/b/drawings/d{}.json", art.range(0, 2));
                if st.files.remove(&path).is_none() || art.coin() {
                    let (x, y) = (art.range(1, 90) * MM / 2, art.range(1, 90) * MM / 2);
                    let l = layer(&mut art).name();
                    let shape = match art.range(0, 2) {
                        0 => format!(
                            r#""at":[{x},{y}],"size_nm":[2000000,2000000],"text":"HO","thickness_nm":300000,"type":"text""#
                        ),
                        1 => format!(
                            r#""end":[{},{}],"start":[{x},{y}],"type":"line","width_nm":200000"#,
                            x + art.range(-6, 6) * MM + 1,
                            y + art.range(-6, 6) * MM,
                        ),
                        _ => format!(
                            r#""end":[{},{}],"fill":true,"start":[{x},{y}],"type":"rect","width_nm":0"#,
                            x + art.range(1, 6) * MM,
                            y + art.range(1, 6) * MM,
                        ),
                    };
                    st.files.insert(
                        path,
                        format!(
                            r#"{{"format":1,"kind":"ryueda.board-drawing","layer":"{l}",{shape}}}"#
                        ),
                    );
                }
            }
            drawn += st
                .files
                .keys()
                .filter(|k| k.starts_with("boards/b/drawings/"))
                .count();
            drilled += st
                .files
                .keys()
                .filter(|k| k.starts_with("boards/b/holes/"))
                .count();
            let (d2, p2) = board(&st);
            let was: BTreeMap<_, _> = live
                .check()
                .shapes
                .pours
                .iter()
                .map(|x| (x.id.clone(), x.grown.clone()))
                .collect();
            let how = live.update(&p2, &p2.boards[&id]).unwrap();
            as_rebuilt(
                &live,
                &p2,
                &id,
                &format!("seed {seed} step {step} edits {done:?} {how:?}"),
            );
            if how == Update::Edited {
                run.edited += 1;
                for k in done {
                    *run.kinds.entry(k).or_insert(0) += 1;
                }
                run.kept += live
                    .check()
                    .shapes
                    .pours
                    .iter()
                    .filter(|x| was.get(&x.id).is_some_and(|w| Arc::ptr_eq(w, &x.grown)))
                    .count();
            }
            _d = d2;
        }
        run.holes = drilled;
        run.drawings = drawn;
        run
    }

    /// #2166: a hole through a track's end hides that the whole track is
    /// too close to its neighbour. The hole filled in, a live check has
    /// the clearance error a rebuild has, though no edit named the track;
    /// drilled again, it has it no more.
    #[test]
    fn a_hole_filled_in_gives_back_the_clearance_error_it_hid() {
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        let (_d0, p0, id) = placed();
        let nets = nets_of(&p0);
        let track = |net: &str, from: i64, to: i64, w: i64| {
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[{from},45000000],[{to},45000000]],"width_nm":{w}}}"#
            )
        };
        // The wide track's end is 50 um from the stub's, under 100 um; the
        // hole takes the whole end off.
        let tracks = [
            (
                "boards/b/tracks/wide.json".to_owned(),
                track(&nets[0], 40_000_000, 44_500_000, 1_000_000),
            ),
            (
                "boards/b/tracks/stub.json".to_owned(),
                track(&nets[1], 45_150_000, 47_000_000, 200_000),
            ),
        ];
        let mut drilled = tracks.to_vec();
        drilled.push((
            "boards/b/holes/h1.json".to_owned(),
            r#"{"at":[44450000,45000000],"drill_nm":1160000,"format":1,"kind":"ryueda.hole"}"#
                .to_owned(),
        ));
        let close = |c: &BoardCheck| {
            c.findings.iter().any(|f| {
                f.code == Code::DrcClearance
                    && f.refs == ["b:track/stub".to_owned(), "b:track/wide".to_owned()]
            })
        };
        let (_d1, with, _) = placed_on(4, &drilled);
        let (_d2, without, _) = placed_on(4, &tracks);
        let mut live = Live::build(&with, &with.boards[&id]).unwrap();
        assert!(!close(live.check()), "the hole hides the error");
        for (p, there, what) in [
            (&without, true, "filled in"),
            (&with, false, "drilled again"),
        ] {
            let how = live.update(p, &p.boards[&id]).unwrap();
            assert_eq!(how, Update::Edited, "{what}");
            assert_eq!(close(live.check()), there, "{what}");
            let fresh = crate::board::drc::check(p, &p.boards[&id]).unwrap();
            assert!(said(live.check()) == said(&fresh), "{what}");
        }
    }

    /// #1383 under 21.C: a plated hole's ring is found in its hole's
    /// piece, so a live edit of the hole judges its ring as a rebuild
    /// does. Moved, a 50 µm ring is still `drc_annular_ring`.
    #[test]
    fn a_plated_hole_moved_keeps_its_rings_finding_as_a_rebuild() {
        let hole = |x: i64| {
            format!(
                r#"{{"format":3,"kind":"ryueda.hole","at":[{x},30000000],"drill_nm":3200000,"plated":true,"pad_nm":3300000}}"#
            )
        };
        let ring = |c: &BoardCheck| -> Vec<Vec<String>> {
            c.findings
                .iter()
                .filter(|f| f.code == crate::error::Code::DrcAnnularRing)
                .map(|f| f.refs.clone())
                .collect()
        };
        let (_d, p, id) = placed_with(&[("boards/b/holes/m1.json".into(), hole(20_000_000))]);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        assert_eq!(ring(live.check()), [[format!("{id}:hole/m1")]]);
        for x in [21_000_000, 22_000_000] {
            let (_d2, p2, _) = placed_with(&[("boards/b/holes/m1.json".into(), hole(x))]);
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
            let c = live.check();
            let d = live.dirty.as_ref().expect("an edit's dirty scope");
            assert!(
                drc::Find::new(&c.conn.built, &c.shapes, drc::Scope::Dirty(d)).in_pieces(),
                "the hole's edit read from the pieces"
            );
            let fresh = drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(ring(c), ring(&fresh), "m1 at {x}");
            assert_eq!(ring(c).len(), 1, "m1 at {x}: {:?}", c.findings);
            assert_eq!(said(c), said(&fresh), "m1 at {x}");
        }
    }

    /// #1615 under 21.C: two parts a merge gave one label, whose
    /// courtyards' finding names their occurrences, moved together and
    /// apart: each edit says what a rebuild says, the overlap gone too.
    #[test]
    fn parts_of_one_label_moved_check_as_a_rebuild() {
        let at = |path: &str, x: i64| {
            let pl = crate::board::file::Placement {
                at: [x, 10_000_000],
                side: crate::board::file::PlacementSide::Top,
                ..crate::board::file::Placement::default()
            };
            (
                format!("boards/b/placements/{path}.json"),
                crate::doc::to_string(&pl, crate::board::PLACEMENT_KIND, 1),
            )
        };
        let board = |x9: i64| {
            let (dir, p) = crate::netlist::tests::project(&[(
                "blocks/top/components/r9.json",
                serde_json::json!({"kind": crate::conn::COMPONENT_KIND, "format": 1,
                    "of": {"id": "r_100k"}, "refdes": "R1",
                    "pins": {"1": "sda", "2": {"rail": "v3v3"}}}),
            )]);
            let r1 = crate::board::file::placement_name("r1");
            let r9 = crate::board::file::placement_name("r9");
            crate::board::shapes::tests::placed_in(dir, p, 2, &[at(&r1, 30_000_000), at(&r9, x9)])
        };
        let (_d, p, id) = board(40_000_000);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let overlap = |c: &BoardCheck| {
            c.findings
                .iter()
                .filter(|f| f.code == crate::error::Code::DrcCourtyardOverlap)
                .count()
        };
        assert_eq!(overlap(live.check()), 0);
        for x9 in [30_300_000, 30_400_000, 40_000_000] {
            let (_d2, p2, _) = board(x9);
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "r9 at {x9}");
            if x9 < 40_000_000 {
                assert_eq!(overlap(&fresh), 1, "r9 at {x9}: {:?}", fresh.findings);
            }
        }
    }

    /// The review of 21.C: three parts of one label, the two clean ones'
    /// courtyards overlapping, while the third moves. The clean pair's
    /// finding is kept, not judged again beside itself.
    #[test]
    fn a_clean_pair_of_one_label_stands_while_a_third_moves() {
        let at = |path: &str, x: i64| {
            let pl = crate::board::file::Placement {
                at: [x, 10_000_000],
                side: crate::board::file::PlacementSide::Top,
                ..crate::board::file::Placement::default()
            };
            (
                format!("boards/b/placements/{path}.json"),
                crate::doc::to_string(&pl, crate::board::PLACEMENT_KIND, 1),
            )
        };
        let r1_like = |name: &str| {
            (
                name.to_owned(),
                serde_json::json!({"kind": crate::conn::COMPONENT_KIND, "format": 1,
                    "of": {"id": "r_100k"}, "refdes": "R1",
                    "pins": {"1": "sda", "2": {"rail": "v3v3"}}}),
            )
        };
        let board = |x1: i64| {
            let extra = [
                r1_like("blocks/top/components/r9.json"),
                r1_like("blocks/top/components/r12.json"),
            ];
            let extra: Vec<(&str, serde_json::Value)> =
                extra.iter().map(|(p, v)| (p.as_str(), v.clone())).collect();
            let (dir, p) = crate::netlist::tests::project(&extra);
            crate::board::shapes::tests::placed_in(
                dir,
                p,
                2,
                &[at("r1", x1), at("r9", 40_000_000), at("r12", 40_300_000)],
            )
        };
        let overlap = |c: &BoardCheck| {
            c.findings
                .iter()
                .filter(|f| f.code == crate::error::Code::DrcCourtyardOverlap)
                .count()
        };
        let (_d, p, id) = board(30_000_000);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        assert_eq!(overlap(live.check()), 1, "{:?}", live.check().findings);
        for x1 in [31_000_000, 32_000_000] {
            let (_d2, p2, _) = board(x1);
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "r1 at {x1}");
        }
    }

    /// The review of 21.C: a track off centre at a via on each end, one
    /// via moved and still touching. The track's findings share an ID, so
    /// a kept one beside one judged again would fold in another order
    /// than a rebuild's.
    #[test]
    fn a_track_off_centre_at_both_ends_keeps_a_rebuilds_order() {
        let (_d, p, id) = placed();
        let net = crate::board::shapes::tests::a_net(&p);
        let via = |x: i64| {
            format!(
                r#"{{"format":1,"kind":"ryueda.via","net":"{net}","at":[{x},30000000],"drill_nm":300000,"diameter_nm":600000}}"#
            )
        };
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[20150000,30000000],[25850000,30000000]],"width_nm":200000}}"#
        );
        let files = |x2: i64| {
            placed_with(&[
                ("boards/b/vias/v1.json".into(), via(20_000_000)),
                ("boards/b/vias/v2.json".into(), via(x2)),
                ("boards/b/tracks/t1.json".into(), track.clone()),
            ])
        };
        let off = |c: &BoardCheck| -> Vec<String> {
            c.findings
                .iter()
                .filter(|f| f.code == crate::error::Code::DrcConnectOffCentre)
                .map(|f| f.details.to_string())
                .collect()
        };
        let (_d1, p1, _) = files(26_000_000);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let first = off(live.check());
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(first[0].contains("also"), "both ends: {first:?}");
        for x2 in [26_050_000, 26_100_000] {
            let (_d2, p2, _) = files(x2);
            assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
            let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
            assert_eq!(off(live.check()), off(&fresh), "v2 at {x2}");
            assert_eq!(said(live.check()), said(&fresh), "v2 at {x2}");
        }
        let _ = p;
    }

    #[test]
    fn a_fork_updated_leaves_the_original_as_it_was() {
        let (_d, p, id) = placed();
        let live = Live::build(&p, &p.boards[&id]).unwrap();
        let before = said(live.check());
        let net = crate::board::shapes::tests::a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[4000000,1000000]],"width_nm":250000}}"#
        );
        let (_d2, p2, _) = placed_with(&[("boards/b/tracks/t1.json".into(), track)]);
        let mut f = live.fork();
        // The fork edits in place: its copper is its own.
        assert_eq!(f.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        assert_eq!(
            said(f.check()),
            said(&crate::board::drc::check(&p2, &p2.boards[&id]).unwrap())
        );
        assert_ne!(said(f.check()), before);
        assert_eq!(said(live.check()), before);
    }

    /// #1475: a via in its own surface pad stays a finding after an edit
    /// elsewhere, as a rebuild says (its code is a scoped rule's).
    /// Seeded edits of tracks and vias on every layer, some on pads and
    /// some leaving a layer empty: after each, the live check equals a
    /// fresh one, the scoped rules found the dirty objects in the pieces,
    /// and the layout's kept layer counts equal a count of its items
    /// (ryueda 21.C, #1127).
    #[test]
    fn seeded_edits_check_as_a_rebuild_from_the_pieces() {
        let (edited, found) = seeded_edits(false);
        assert!(edited > 24 && found > 24, "edited {edited}, found {found}");
    }

    /// ryueda 25.A: the same edits with half the vias leaving unused
    /// copper out. The live check equals a fresh one after each, and most
    /// steps take the edit path (the scoped rules then read the shapes,
    /// not the pieces).
    #[test]
    fn seeded_edits_on_a_flashing_board_check_as_a_rebuild() {
        let (edited, _) = seeded_edits(true);
        assert!(edited > 24, "edited {edited}");
    }

    /// [`seeded_edits_check_as_a_rebuild_from_the_pieces`]' steps: how
    /// many updates edited in place, and how many found their dirty
    /// objects in the pieces.
    fn seeded_edits(flash: bool) -> (usize, usize) {
        use crate::board::shapes::tests::placed_on;
        let (_d0, p0, id) = placed_on(4, &[]);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        let pads: Vec<(i64, i64, String)> = base
            .shapes
            .pads
            .iter()
            .filter_map(|p| Some((p.at.x, p.at.y, p.net.clone()?)))
            .collect();
        assert!(!pads.is_empty());
        let net = crate::board::shapes::tests::a_net(&p0);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        let mut files: std::collections::BTreeMap<String, String> = Default::default();
        let mut live = Live::build(&p0, &p0.boards[&id]).unwrap();
        let (mut found, mut edited) = (0, 0);
        for step in 0..48 {
            let on_pad = next(2) == 0;
            let (x, y, n) = if on_pad {
                let p = &pads[next(pads.len())];
                (p.0, p.1, p.2.clone())
            } else {
                (
                    1_000_000 + next(40) as i64 * 500_000,
                    1_000_000 + next(40) as i64 * 500_000,
                    net.clone(),
                )
            };
            match next(6) {
                0 | 1 => {
                    let layer = ["top", "in1", "in2", "bottom"][next(4)];
                    files.insert(
                        format!("boards/b/tracks/t{}.json", next(6)),
                        format!(
                            r#"{{"format":1,"kind":"ryueda.track","layer":"{layer}","net":"{n}","points":[[{x},{y}],[{},{y}]],"width_nm":{}}}"#,
                            x + 400_000,
                            [80_000, 250_000][next(2)]
                        ),
                    );
                }
                2 | 3 => {
                    let k = next(4);
                    let drill = [150_000, 300_000][next(2)];
                    let text = if flash && k % 2 == 0 {
                        let unused = ["remove", "remove_keep_ends"][k / 2];
                        format!(
                            r#"{{"format":3,"kind":"ryueda.via","net":"{n}","at":[{x},{y}],"drill_nm":{drill},"diameter_nm":600000,"unused":"{unused}"}}"#
                        )
                    } else {
                        format!(
                            r#"{{"format":1,"kind":"ryueda.via","net":"{n}","at":[{x},{y}],"drill_nm":{drill},"diameter_nm":600000}}"#
                        )
                    };
                    files.insert(format!("boards/b/vias/v{k}.json"), text);
                }
                _ => {
                    if !files.is_empty() {
                        let k = files.keys().nth(next(files.len())).cloned().unwrap();
                        files.remove(&k);
                    }
                }
            }
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let b = &p.boards[&id];
            edited += usize::from(live.update(&p, b).unwrap() == Update::Edited);
            let fresh = drc::check(&p, b).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {step}");
            let c = live.check();
            assert_eq!(
                c.conn.built.used,
                crate::board::layout::used_of(&c.conn.built.layout),
                "step {step}"
            );
            if let Some(d) = &live.dirty {
                found += usize::from(
                    drc::Find::new(&c.conn.built, &c.shapes, drc::Scope::Dirty(d)).in_pieces(),
                );
            }
        }
        (edited, found)
    }

    /// Two nets of the netlist fixture's parts.
    fn two_nets(c: &BoardCheck) -> [String; 2] {
        let nets: std::collections::BTreeSet<&String> = c
            .shapes
            .pads
            .iter()
            .filter_map(|p| p.net.as_ref())
            .collect();
        let mut nets = nets.into_iter().cloned();
        [nets.next().unwrap(), nets.next().expect("two nets")]
    }

    fn track_file(net: &str, a: [i64; 2], b: [i64; 2]) -> String {
        format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[{},{}],[{},{}]],"width_nm":200000}}"#,
            a[0], a[1], b[0], b[1]
        )
    }

    fn hole_file(at: [i64; 2], drill: i64) -> String {
        format!(
            r#"{{"at":[{},{}],"drill_nm":{drill},"format":1,"kind":"ryueda.hole"}}"#,
            at[0], at[1]
        )
    }

    /// #2930: a track a hole cuts in two, one half of which joins two
    /// pairs of tracks whose far ends lie too close. Joined they are a
    /// short and no gap; apart, a gap again. What the half touches is
    /// resolved again by the copper's edit, so judged anyway; the far ends
    /// are only on its island.
    #[test]
    fn a_track_cut_in_two_joins_what_either_half_touches() {
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        const MM: i64 = 1_000_000;
        // Either half may be the track's first piece: one way, and mirrored
        // about the hole.
        for way in [-1, 1] {
            let (_d0, p0, id) = placed_on(2, &[]);
            let [a, b] = two_nets(&drc::check(&p0, &p0.boards[&id]).unwrap());
            let at = |x: i64, y: i64| [15 * MM + way * x, 30 * MM + y];
            let (near_y, far_y) = (3 * MM, 3 * MM + 250_000);
            let mut files: std::collections::BTreeMap<String, String> = [
                ("holes/h", hole_file(at(0, 0), MM)),
                (
                    "tracks/m1",
                    track_file(&a, at(2 * MM, 0), at(2 * MM, near_y)),
                ),
                (
                    "tracks/m2",
                    track_file(&b, at(4 * MM, 0), at(4 * MM, far_y)),
                ),
                // Their far ends, 50 um apart.
                (
                    "tracks/n1",
                    track_file(&a, at(2 * MM, near_y), at(3_500_000, near_y)),
                ),
                (
                    "tracks/n2",
                    track_file(&b, at(4 * MM, far_y), at(2_500_000, far_y)),
                ),
            ]
            .into_iter()
            .map(|(k, v)| (format!("boards/b/{k}.json"), v))
            .collect();
            let cut = track_file(&a, at(-5 * MM, 0), at(5 * MM, 0));
            let list = |f: &std::collections::BTreeMap<String, String>| -> Vec<(String, String)> {
                f.clone().into_iter().collect()
            };
            let (_d1, p1, _) = placed_on(2, &list(&files));
            let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
            let near = |c: &BoardCheck| {
                c.findings
                    .iter()
                    .any(|f| f.code == Code::DrcClearance && f.refs == ["b:track/n1", "b:track/n2"])
            };
            assert!(near(live.check()));
            let path = "boards/b/tracks/a1.json";
            for on in [true, false, true, false] {
                if on {
                    files.insert(path.to_owned(), cut.clone());
                } else {
                    files.remove(path);
                }
                let (_d, p, _) = placed_on(2, &list(&files));
                let bf = &p.boards[&id];
                assert_eq!(live.update(&p, bf).unwrap(), Update::Edited);
                let fresh = drc::check(&p, bf).unwrap();
                assert_eq!(
                    near(&fresh),
                    !on,
                    "a fresh check, {way}, the track there: {on}"
                );
                assert_eq!(
                    said(live.check()),
                    said(&fresh),
                    "{way}, the track there: {on}"
                );
            }
        }
    }

    /// #2930: tracks of two nets, vias and bare holes crowded into five
    /// millimetres by three, so holes cut tracks in pieces that touch
    /// different copper: after each edit the live check equals a fresh
    /// one, findings kept too long and findings missed alike.
    /// `RYUEDA_SEED` and `RYUEDA_SEEDS` run others, as `board_props` does.
    #[test]
    fn seeded_edits_of_tracks_cut_by_holes_check_as_a_rebuild() {
        use crate::board::shapes::tests::placed_on;
        use rayon::prelude::*;
        let (_d0, p0, id) = placed_on(2, &[]);
        let nets = two_nets(&drc::check(&p0, &p0.boards[&id]).unwrap());
        let var = |n: &str| std::env::var(n).ok().and_then(|v| v.parse::<u64>().ok());
        let first = var("RYUEDA_SEED").unwrap_or(0);
        let seeds = var("RYUEDA_SEEDS").unwrap_or(if cfg!(debug_assertions) { 8 } else { 64 });
        let run = |seed: u64| -> (usize, Vec<String>) {
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = move |m: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % m as u64) as usize
            };
            let mut files: std::collections::BTreeMap<String, String> = Default::default();
            let (_d, p, _) = placed_on(2, &[]);
            let mut live = Live::build(&p, &p.boards[&id]).unwrap();
            let (mut cut, mut wrong) = (0, Vec::new());
            for step in 0..60 {
                for _ in 0..1 + next(3) {
                    let mut at = || {
                        [
                            20_000_000 + next(500) as i64 * 10_000,
                            30_000_000 + next(300) as i64 * 10_000,
                        ]
                    };
                    let (from, to) = (at(), at());
                    let net = &nets[next(2)];
                    let k = next(10);
                    let (name, text) = match next(8) {
                        0 | 1 => (
                            format!("holes/h{}", k % 5),
                            hole_file(from, [600_000, 1_000_000, 1_400_000][next(3)]),
                        ),
                        2..=4 => (format!("tracks/t{k}"), track_file(net, from, to)),
                        5 => (
                            format!("vias/v{}", k % 4),
                            format!(
                                r#"{{"format":1,"kind":"ryueda.via","net":"{net}","at":[{},{}],"drill_nm":300000,"diameter_nm":600000}}"#,
                                from[0], from[1]
                            ),
                        ),
                        _ => {
                            if !files.is_empty() {
                                let k = files.keys().nth(next(files.len())).cloned().unwrap();
                                files.remove(&k);
                            }
                            continue;
                        }
                    };
                    files.insert(format!("boards/b/{name}.json"), text);
                }
                let list: Vec<(String, String)> = files.clone().into_iter().collect();
                let (_d, p, _) = placed_on(2, &list);
                let b = &p.boards[&id];
                live.update(&p, b).unwrap();
                let fresh = drc::check(&p, b).unwrap();
                let copper = &fresh.conn.copper;
                cut += usize::from(copper.items().any(|(k, _)| copper.pieces(k) > 1));
                if said(live.check()) != said(&fresh) {
                    let [kept, anew] = [live.check(), &fresh].map(|c| {
                        let all = c.findings.iter().chain(c.lint.iter().map(|f| &**f));
                        all.map(|f| format!("{:?} {:?} {}", f.code, f.refs, f.details))
                            .collect::<std::collections::BTreeSet<String>>()
                    });
                    wrong.push(format!(
                        "seed {seed}, step {step}: kept too long {:#?}, missed {:#?}",
                        kept.difference(&anew).collect::<Vec<_>>(),
                        anew.difference(&kept).collect::<Vec<_>>(),
                    ));
                    live = Live::build(&p, b).unwrap();
                }
            }
            (cut, wrong)
        };
        let runs: Vec<(usize, Vec<String>)> =
            (first..first + seeds).into_par_iter().map(run).collect();
        let wrong: Vec<&String> = runs.iter().flat_map(|r| &r.1).collect();
        assert!(wrong.is_empty(), "{} steps differ: {wrong:#?}", wrong.len());
        // Most steps have an item in pieces, or the property says little.
        let cut: usize = runs.iter().map(|r| r.0).sum();
        assert!(cut > seeds as usize * 30, "{cut} steps with a cut item");
    }

    /// ryueda 16.D under 21.C: `copper_sliver` is regional too; an 80 µm
    /// track (under the preset's least) made and taken away says what a
    /// rebuild says.
    #[test]
    fn a_sliver_made_and_cleared_by_edits_checks_as_a_rebuild() {
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        let (_d0, p0, id) = placed_on(4, &[]);
        let a = crate::board::shapes::tests::a_net(&p0);
        const MM: i64 = 1_000_000;
        let thin = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{a}","points":[[{},{}],[{},{}]],"width_nm":80000}}"#,
            2 * MM,
            30 * MM,
            6 * MM,
            30 * MM
        );
        let mut files: std::collections::BTreeMap<String, String> = Default::default();
        let (_d1, p1, _) = placed_on(4, &[]);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let slivers = |c: &BoardCheck| {
            c.findings
                .iter()
                .filter(|f| f.code == Code::CopperSliver)
                .count()
        };
        assert_eq!(slivers(live.check()), 0);
        for (i, (on, want)) in [(true, 1), (false, 0)].into_iter().enumerate() {
            if on {
                files.insert("boards/b/tracks/thin.json".to_owned(), thin.clone());
            } else {
                files.remove("boards/b/tracks/thin.json");
            }
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "step {i}");
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {i}");
            assert_eq!(slivers(&fresh), want, "step {i}");
        }
    }

    /// ryueda 16.D under 21.C: `copper_antenna` is regional, its last
    /// findings kept away from an edit's marks, so a via landing on a
    /// lone track's end, and going again, says what a rebuild says.
    #[test]
    fn a_regional_finding_goes_when_copper_lands_near_it() {
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        let (_d0, p0, id) = placed_on(4, &[]);
        let a = crate::board::shapes::tests::a_net(&p0);
        const MM: i64 = 1_000_000;
        let t1 = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{a}","points":[[{},{}],[{},{}]],"width_nm":200000}}"#,
            2 * MM,
            30 * MM,
            6 * MM,
            30 * MM
        );
        let v1 = format!(
            r#"{{"format":1,"kind":"ryueda.via","net":"{a}","at":[{},{}],"drill_nm":300000,"diameter_nm":600000}}"#,
            6 * MM,
            30 * MM
        );
        let mut files: std::collections::BTreeMap<String, String> =
            [("boards/b/tracks/t1.json".to_owned(), t1)]
                .into_iter()
                .collect();
        let list: Vec<(String, String)> = files.clone().into_iter().collect();
        let (_d1, p1, _) = placed_on(4, &list);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        // Each antenna's first reference and where it is.
        let antennae = |c: &BoardCheck| {
            let mut v: Vec<(String, serde_json::Value)> = c
                .findings
                .iter()
                .filter(|f| f.code == Code::CopperAntenna)
                .map(|f| (f.refs[0].clone(), f.details["at"].clone()))
                .collect();
            v.sort_by_key(|(r, at)| (r.clone(), at.to_string()));
            v
        };
        let at = |x: i64| serde_json::json!([x * MM, 30 * MM]);
        let t1 = format!("{id}:track/t1");
        let (start, end) = (format!("{t1}#start"), format!("{t1}#end"));
        let both = vec![(end.clone(), at(6)), (start.clone(), at(2))];
        assert_eq!(antennae(live.check()), both);
        // The via holds t1's end, and is joined on top alone: an antenna
        // of its own.
        let held = vec![(start.clone(), at(2)), (format!("{id}:via/v1"), at(6))];
        for (i, (via, want)) in [(true, held), (false, both)].into_iter().enumerate() {
            if via {
                files.insert("boards/b/vias/v1.json".to_owned(), v1.clone());
            } else {
                files.remove("boards/b/vias/v1.json");
            }
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "step {i}");
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {i}");
            assert_eq!(antennae(&fresh), want, "step {i}");
        }
    }

    /// Seeded edits about two whole pours (top and in1, of two nets):
    /// tracks of either net on either layer, which join, cut and split
    /// the pours' islands, vias inside them, and deletes. After each the
    /// live check equals a fresh one, and edits took the pour gaps of the
    /// pieces they didn't change from the last check (plan 1478 addendum
    /// 7).
    /// ryueda 16.C under 21.C: `drc_reference_split` and `pour_neck` judge
    /// the whole board in every check, so an edit that makes or clears
    /// either says what a rebuild says.
    #[test]
    fn splits_and_necks_after_an_edit_check_as_a_rebuild() {
        use crate::board::file::{Contour, CopperLayer, Op};
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        let (_d0, p0, id) = placed_on(4, &[]);
        let a = crate::board::shapes::tests::a_net(&p0);
        let b = drc::check(&p0, &p0.boards[&id])
            .unwrap()
            .shapes
            .pads
            .iter()
            .filter_map(|p| p.net.clone())
            .find(|n| *n != a)
            .expect("two nets");
        const MM: i64 = 1_000_000;
        // Two pours of different nets on in1, side by side, clear of the
        // parts, with a 2 mm split between them under top.
        let pour = |net: &str, x0: i64| {
            let mut c = Contour::rect(20 * MM, 20 * MM);
            c.start = [c.start[0] + x0, c.start[1] + 20 * MM];
            for e in &mut c.edges {
                if let Op::Line { to } = e {
                    *to = [to[0] + x0, to[1] + 20 * MM];
                }
            }
            let p = crate::board::pour::Pour {
                whole: false,
                contour: Some(c),
                ..crate::board::pour::Pour::whole(net, CopperLayer::Inner(1))
            };
            crate::doc::to_string(&p, crate::board::file::POUR_KIND, 1)
        };
        let via = |net: &str, x: i64, y: i64| {
            format!(
                r#"{{"format":1,"kind":"ryueda.via","net":"{net}","at":[{x},{y}],"drill_nm":300000,"diameter_nm":600000}}"#
            )
        };
        let track = |net: &str, layer: &str, from: (i64, i64), to: (i64, i64), w: i64| {
            format!(
                r#"{{"format":1,"kind":"ryueda.track","layer":"{layer}","net":"{net}","points":[[{},{}],[{},{}]],"width_nm":{w}}}"#,
                from.0, from.1, to.0, to.1
            )
        };
        let mut files: std::collections::BTreeMap<String, String> = [
            ("boards/b/pours/pa.json".to_owned(), pour(&a, 0)),
            ("boards/b/pours/pb.json".to_owned(), pour(&b, 22 * MM)),
            // Each pour's own vias either side of where it is pinched
            // below, so no half is an island.
            ("boards/b/vias/a1.json".to_owned(), via(&a, 4 * MM, 30 * MM)),
            ("boards/b/vias/a2.json".to_owned(), via(&a, 16 * MM, 30 * MM)),
            ("boards/b/vias/b1.json".to_owned(), via(&b, 32 * MM, 30 * MM)),
            (
                "boards/b/rules.json".to_owned(),
                r#"{"defaults":{"plane_neck_min_nm":2000000},"format":1,"kind":"ryueda.board-rules"}"#
                    .to_owned(),
            ),
        ]
        .into_iter()
        .collect();
        let list: Vec<(String, String)> = files.clone().into_iter().collect();
        let (_d1, p1, _) = placed_on(4, &list);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let codes =
            |c: &BoardCheck, code: Code| c.findings.iter().filter(|f| f.code == code).count();
        assert_eq!(codes(live.check(), Code::DrcReferenceSplit), 0);
        assert_eq!(codes(live.check(), Code::PourNeck), 0);
        let split = "boards/b/tracks/s.json".to_owned();
        let pinch = [
            "boards/b/tracks/n1.json".to_owned(),
            "boards/b/tracks/n2.json".to_owned(),
        ];
        // A top track across the split; then another net's two tracks on
        // in1 pinching pour a to about a millimetre at x = 10 mm; then each
        // taken away again.
        // Each step: the files it writes (or, with None, removes), and the
        // splits and necks a check then finds.
        type Step = (Vec<(String, Option<String>)>, usize, usize);
        let steps: Vec<Step> = vec![
            (
                vec![(
                    split.clone(),
                    Some(track(
                        &a,
                        "top",
                        (15 * MM, 35 * MM),
                        (27 * MM, 35 * MM),
                        200_000,
                    )),
                )],
                1,
                0,
            ),
            (
                vec![
                    (
                        pinch[0].clone(),
                        Some(track(&b, "in1", (10 * MM, 19 * MM), (10 * MM, 29 * MM), MM)),
                    ),
                    (
                        pinch[1].clone(),
                        Some(track(&b, "in1", (10 * MM, 31 * MM), (10 * MM, 41 * MM), MM)),
                    ),
                ],
                1,
                1,
            ),
            (vec![(split.clone(), None)], 0, 1),
            (
                vec![(pinch[0].clone(), None), (pinch[1].clone(), None)],
                0,
                0,
            ),
        ];
        for (i, (edits, splits, necks)) in steps.into_iter().enumerate() {
            for (k, v) in edits {
                match v {
                    Some(v) => files.insert(k, v),
                    None => files.remove(&k),
                };
            }
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "step {i}");
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {i}");
            assert_eq!(
                (
                    codes(&fresh, Code::DrcReferenceSplit),
                    codes(&fresh, Code::PourNeck)
                ),
                (splits, necks),
                "step {i}: {:#?}",
                fresh
                    .findings
                    .iter()
                    .filter(|f| matches!(f.code, Code::DrcReferenceSplit | Code::PourNeck))
                    .map(|f| &f.message)
                    .collect::<Vec<_>>()
            );
        }
        // ryueda 25.A: an edit judges splits again only on the tracks it
        // reached. The split put back; a track far from it (its finding
        // kept, not judged again); pour b's contour moved under it; a via
        // beside it. Each says what a rebuild says.
        let judged = || {
            crate::board::controlled::SPLIT_JUDGED
                .with(|c| c.take())
                .expect("an edit's check judged splits")
        };
        let far = "boards/b/tracks/far.json".to_owned();
        type Near = (Vec<(String, String)>, usize, bool);
        let near: Vec<Near> = vec![
            (
                vec![(
                    split.clone(),
                    track(&a, "top", (15 * MM, 35 * MM), (27 * MM, 35 * MM), 200_000),
                )],
                1,
                true,
            ),
            (
                vec![(
                    far.clone(),
                    track(&a, "top", (40 * MM, 5 * MM), (45 * MM, 5 * MM), 200_000),
                )],
                1,
                false,
            ),
            (
                vec![("boards/b/pours/pb.json".to_owned(), pour(&b, 23 * MM))],
                1,
                true,
            ),
            (
                vec![(
                    "boards/b/vias/b2.json".to_owned(),
                    via(&b, 25 * MM, 34 * MM),
                )],
                1,
                true,
            ),
        ];
        for (i, (edits, splits, split_judged)) in near.into_iter().enumerate() {
            files.extend(edits);
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "near {i}");
            let (n, of) = judged();
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "near {i}");
            assert_eq!(codes(&fresh, Code::DrcReferenceSplit), splits, "near {i}");
            if split_judged {
                assert!(n >= 1, "near {i}: the split track judged again");
            } else {
                assert_eq!((n, of), (1, 2), "near {i}: only the far track judged");
            }
        }
        files.remove(&far);
        files.remove("boards/b/vias/b2.json");
        files.insert("boards/b/pours/pb.json".to_owned(), pour(&b, 22 * MM));
        // Then seeded edits on the same board: the split and the pinch put
        // back and taken away, tracks of either net on top or in1, vias,
        // and deletes. Each says what a rebuild says, and some find splits
        // and necks.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        let (mut saw_split, mut saw_neck) = (0, 0);
        for step in 0..24 {
            let net = [&a, &b][next(2)].clone();
            let x = (2 + next(38) as i64) * MM;
            let y = (21 + next(18) as i64) * MM;
            match next(7) {
                // The split and the pinch above, put back or taken away.
                5 => {
                    if files.remove(&split).is_none() {
                        files.insert(
                            split.clone(),
                            track(&a, "top", (15 * MM, 35 * MM), (27 * MM, 35 * MM), 200_000),
                        );
                    }
                }
                6 => {
                    if files.remove(&pinch[0]).is_none() {
                        files.insert(
                            pinch[0].clone(),
                            track(&b, "in1", (10 * MM, 19 * MM), (10 * MM, 29 * MM), MM),
                        );
                    }
                    if files.remove(&pinch[1]).is_none() {
                        files.insert(
                            pinch[1].clone(),
                            track(&b, "in1", (10 * MM, 31 * MM), (10 * MM, 41 * MM), MM),
                        );
                    }
                }
                0 | 1 => {
                    let layer = ["top", "in1"][next(2)];
                    let (to, w) = if next(2) == 0 {
                        ((x + [3, 12][next(2)] * MM, y), 200_000)
                    } else {
                        ((x, y + [3, 8][next(2)] * MM), MM)
                    };
                    files.insert(
                        format!("boards/b/tracks/r{}.json", next(6)),
                        track(&net, layer, (x, y), to, w),
                    );
                }
                2 => {
                    files.insert(format!("boards/b/vias/r{}.json", next(4)), via(&net, x, y));
                }
                _ => {
                    let edits: Vec<String> = files
                        .keys()
                        .filter(|k| k.contains("/tracks/r") || k.contains("/vias/r"))
                        .cloned()
                        .collect();
                    if !edits.is_empty() {
                        files.remove(&edits[next(edits.len())]);
                    }
                }
            }
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            live.update(&p, bf).unwrap();
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "seeded step {step}");
            saw_split += codes(&fresh, Code::DrcReferenceSplit);
            saw_neck += codes(&fresh, Code::PourNeck);
        }
        assert!(
            saw_split > 0 && saw_neck > 0,
            "splits {saw_split}, necks {saw_neck}"
        );
    }

    /// ryueda 16.D's SMD rules after an edit that moves a pad but not the
    /// clean track entering it: the pad is dirty, so its entry, corner and
    /// neck are judged again against every track, not only the dirty ones
    /// (the bars' prefilter, which a seeded edit alone didn't reach).
    #[test]
    fn a_moved_pad_judges_its_clean_track_again() {
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        let (_d0, p0, id) = placed_on(2, &[]);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        let pd = base
            .shapes
            .pads
            .iter()
            .find(|p| p.net.is_some() && p.top != p.bottom && !p.inner)
            .expect("an SMD pad with a net")
            .clone();
        let net = pd.net.clone().unwrap();
        let layer = if pd.top { "top" } else { "bottom" };
        // A track from the pad's centre out at 45 degrees: it enters off
        // the pad's axis, so smd_entry has something to say.
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"{layer}","net":"{net}","points":[[{},{}],[{},{}]],"width_nm":150000}}"#,
            pd.at.x,
            pd.at.y,
            pd.at.x + 3_000_000,
            pd.at.y + 3_000_000
        );
        let name = crate::board::file::placement_name(&pd.occurrence);
        let placed = p0.boards[&id].placements[&pd.occurrence]
            .item
            .clone()
            .unwrap();
        let moved = |dx: i64| {
            let mut pl = placed.clone();
            pl.at = [pl.at[0] + dx, pl.at[1]];
            crate::doc::to_string(&pl, super::super::PLACEMENT_KIND, 1)
        };
        let smd = |c: &BoardCheck| {
            c.findings
                .iter()
                .filter(|f| matches!(f.code, Code::SmdEntry | Code::SmdToCorner | Code::SmdNeck))
                .count()
        };
        let mut files = vec![("boards/b/tracks/t.json".to_owned(), track)];
        let (_d1, p1, _) = placed_on(2, &files);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        assert!(smd(live.check()) > 0, "{:#?}", live.check().findings);
        // The part moved a little (the track still enters its pad), far
        // away (it no longer does), and back.
        for (i, dx) in [40_000, 6_000_000, 0].into_iter().enumerate() {
            files.retain(|(k, _)| !k.contains("/placements/"));
            files.push((format!("boards/b/placements/{name}.json"), moved(dx)));
            let (_d, p, _) = placed_on(2, &files);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "step {i}");
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {i}");
            assert_eq!(smd(&fresh) > 0, dx != 6_000_000, "step {i}");
        }
    }

    /// ryueda 16.D's sliver prefilter: a layer is judged when any part on
    /// it is under its least. Two boards where only one kind of part is:
    /// pads (the least raised between a pad's sides, no tracks), and a
    /// footprint's 80 µm copper finger, out past its pad (a sliver) or
    /// wholly inside it (none: the pad's copper is judged with it). A part moved by an
    /// edit says what a rebuild says, and the slivers are found.
    fn sliver_after_a_move(pad: bool, graphic: Option<[i64; 2]>, found: bool) {
        use crate::board::shapes::tests::{placed_on, with_graphic};
        use crate::error::Code;
        let build = |files: &[(String, String)]| {
            let (d, mut p, id) = placed_on(2, files);
            if let Some([from, to]) = graphic {
                // Along the footprint's x axis, over its pad at +x (its
                // copper from 0.24 to 0.78 mm).
                with_graphic(
                    &mut p,
                    "copper.top",
                    serde_json::json!({"type": "line", "start": [from, 0], "end": [to, 0], "width_nm": 80_000}),
                );
            }
            (d, p, id)
        };
        let mut files: Vec<(String, String)> = Vec::new();
        if pad {
            // The least between a top pad's sides: under its short side,
            // so the opening takes it all, and over its long one, so what
            // it takes is a sliver, not a corner's remnant
            // (`ryu_copper::fill::slivers`).
            let (_d, p, id) = build(&files);
            let c = drc::check(&p, &p.boards[&id]).unwrap();
            let pd = c
                .shapes
                .pads
                .iter()
                .filter(|p| p.net.is_some() && p.top && !p.bottom)
                .max_by_key(|p| (p.size[0] - p.size[1]).abs())
                .expect("a top pad with a net");
            let (short, long) = (pd.size[0].min(pd.size[1]), pd.size[0].max(pd.size[1]));
            assert!(long - short > 20_000, "{:?}", pd.size);
            let least = short + (long - short) / 2;
            files.push((
                "boards/b/rules.json".to_owned(),
                format!(
                    r#"{{"defaults":{{"copper_sliver_min_nm":{least}}},"format":1,"kind":"ryueda.board-rules"}}"#
                ),
            ));
        }
        let (_d0, p0, id) = build(&files);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        // No track or via: only the pads, or the graphic, are under the
        // least.
        assert!(base.shapes.tracks.is_empty() && base.shapes.vias.is_empty());
        let slivers = |c: &BoardCheck| {
            c.findings
                .iter()
                .filter(|f| f.code == Code::CopperSliver)
                .count()
        };
        assert_eq!(slivers(&base) > 0, found, "{:#?}", base.findings);
        // The part the sliver is on.
        let at: Vec<i64> = base
            .findings
            .iter()
            .find(|f| f.code == Code::CopperSliver)
            .map_or(vec![0, 0], |f| {
                serde_json::from_value(f.details["at"].clone()).unwrap()
            });
        let occ = base
            .shapes
            .pads
            .iter()
            .min_by_key(|p| (p.at.x - at[0]).abs() + (p.at.y - at[1]).abs())
            .unwrap()
            .occurrence
            .clone();
        let name = crate::board::file::placement_name(&occ);
        let placed = p0.boards[&id].placements[&occ].item.clone().unwrap();
        let mut live = Live::build(&p0, &p0.boards[&id]).unwrap();
        for (i, dx) in [40_000, -30_000, 0].into_iter().enumerate() {
            let mut pl = placed.clone();
            pl.at = [pl.at[0] + dx, pl.at[1]];
            files.retain(|(k, _)| !k.contains("/placements/"));
            files.push((
                format!("boards/b/placements/{name}.json"),
                crate::doc::to_string(&pl, super::super::PLACEMENT_KIND, 1),
            ));
            let (_d, p, _) = build(&files);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "step {i}");
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {i}");
            assert_eq!(slivers(&fresh) > 0, found, "step {i}");
        }
    }

    #[test]
    fn a_layer_whose_only_narrow_parts_are_pads_is_judged() {
        sliver_after_a_move(true, None, true);
    }

    #[test]
    fn a_layer_whose_only_narrow_part_is_a_graphic_is_judged() {
        // Out from the origin past the pad: a sliver beside it.
        sliver_after_a_move(false, Some([0, 600_000]), true);
        // Wholly inside the pad: the pad's copper holds it, so none. A
        // layer left unjudged would see the finger alone.
        sliver_after_a_move(false, Some([400_000, 620_000]), false);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "release only: seeded edits about pours")]
    fn seeded_edits_about_pours_check_as_a_rebuild() {
        use crate::board::file::CopperLayer;
        use crate::board::shapes::tests::placed_on;
        let (_d0, p0, id) = placed_on(4, &[]);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        let pads: Vec<(i64, i64, String)> = base
            .shapes
            .pads
            .iter()
            .filter_map(|p| Some((p.at.x, p.at.y, p.net.clone()?)))
            .collect();
        let a = crate::board::shapes::tests::a_net(&p0);
        let b = pads
            .iter()
            .map(|p| p.2.clone())
            .find(|n| *n != a)
            .expect("two nets");
        let pour = |net: &str, layer| {
            // Under the rules' clearance, so the fills come close
            // enough to other copper for gaps to judge.
            let mut p = crate::board::pour::Pour::whole(net, layer);
            p.clearance_nm = Some(60_000);
            crate::doc::to_string(&p, crate::board::file::POUR_KIND, 1)
        };
        let mut files: std::collections::BTreeMap<String, String> = [
            (
                "boards/b/pours/p1.json".to_owned(),
                pour(&a, CopperLayer::Top),
            ),
            (
                "boards/b/pours/p2.json".to_owned(),
                pour(&b, CopperLayer::Inner(1)),
            ),
        ]
        .into_iter()
        .collect();
        // A grid of vias of either net through both pours, clear of the
        // parts: hole gaps on every pour (never deleted below).
        for i in 0..8i64 {
            let (x, y, net) = (
                5_000_000 + (i % 4) * 10_000_000,
                25_000_000 + (i / 4) * 12_000_000,
                [&a, &b][(i % 2) as usize],
            );
            files.insert(
                format!("boards/b/vias/g{i}.json"),
                format!(
                    r#"{{"format":1,"kind":"ryueda.via","net":"{net}","at":[{x},{y}],"drill_nm":300000,"diameter_nm":600000}}"#
                ),
            );
        }
        let list: Vec<(String, String)> = files.clone().into_iter().collect();
        let (_d1, p1, _) = placed_on(4, &list);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        let (mut edited, mut reusing, mut gaps) = (0, 0, 0);
        for step in 0..30 {
            let n = [&a, &b][next(2)].clone();
            let (x, y) = if next(2) == 0 {
                let p = &pads[next(pads.len())];
                (p.0, p.1)
            } else {
                (
                    2_000_000 + next(20) as i64 * 2_000_000,
                    2_000_000 + next(20) as i64 * 2_000_000,
                )
            };
            match next(6) {
                0 | 1 => {
                    let layer = ["top", "in1", "bottom"][next(3)];
                    files.insert(
                        format!("boards/b/tracks/t{}.json", next(5)),
                        format!(
                            r#"{{"format":1,"kind":"ryueda.track","layer":"{layer}","net":"{n}","points":[[{x},{y}],[{},{y}]],"width_nm":{}}}"#,
                            x + [600_000, 6_000_000][next(2)],
                            [150_000, 400_000][next(2)]
                        ),
                    );
                }
                2 | 3 => {
                    files.insert(
                        format!("boards/b/vias/v{}.json", next(8)),
                        format!(
                            r#"{{"format":1,"kind":"ryueda.via","net":"{n}","at":[{x},{y}],"drill_nm":300000,"diameter_nm":600000}}"#
                        ),
                    );
                }
                _ => {
                    let edits: Vec<String> = files
                        .keys()
                        .filter(|k| !k.contains("/pours/") && !k.contains("/vias/g"))
                        .cloned()
                        .collect();
                    if !edits.is_empty() {
                        files.remove(&edits[next(edits.len())]);
                    }
                }
            }
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            edited += usize::from(live.update(&p, bf).unwrap() == Update::Edited);
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {step}");
            // The held gaps are a rebuild's, island by island.
            let held = &live.check().gaps;
            assert!(held.entries() > 0, "step {step}: no pour gaps held");
            if let Some(what) = held.differs_from(&fresh.gaps) {
                panic!("step {step}: {what} aren't a rebuild's");
            }
            reusing += usize::from(live.check().gaps.reused > 0);
            gaps += live.check().gaps.reused;
        }
        assert!(
            edited > 20 && reusing >= 5 && gaps > 40,
            "edited {edited}, reusing {reusing}, gaps {gaps}"
        );
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "a rebuild a step; run in release")]
    fn edits_after_a_large_cached_state_walk_only_what_they_change() {
        use crate::board::file::CopperLayer;
        use crate::board::shapes::tests::placed_on;
        let (_d0, p0, id) = placed_on(4, &[]);
        let a = crate::board::shapes::tests::a_net(&p0);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        let b = base
            .shapes
            .pads
            .iter()
            .filter_map(|p| p.net.clone())
            .find(|n| *n != a)
            .expect("two nets");
        let pour = |net: &str, layer| {
            let mut p = crate::board::pour::Pour::whole(net, layer);
            p.clearance_nm = Some(60_000);
            crate::doc::to_string(&p, crate::board::file::POUR_KIND, 1)
        };
        let mut files: std::collections::BTreeMap<String, String> = [
            (
                "boards/b/pours/p1.json".to_owned(),
                pour(&a, CopperLayer::Top),
            ),
            (
                "boards/b/pours/p2.json".to_owned(),
                pour(&b, CopperLayer::Inner(1)),
            ),
        ]
        .into_iter()
        .collect();
        // 84 vias of either net through both pours, clear of the parts:
        // a held state many times what one edit changes.
        for i in 0..84i64 {
            let (x, y, net) = (
                3_000_000 + (i % 12) * 4_000_000,
                20_000_000 + (i / 12) * 4_000_000,
                [&a, &b][(i % 2) as usize],
            );
            files.insert(
                format!("boards/b/vias/g{i}.json"),
                format!(
                    r#"{{"format":1,"kind":"ryueda.via","net":"{net}","at":[{x},{y}],"drill_nm":300000,"diameter_nm":600000}}"#
                ),
            );
        }
        let list: Vec<(String, String)> = files.clone().into_iter().collect();
        let (_d1, p1, _) = placed_on(4, &list);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let held = live.check().gaps.gaps();
        assert!(held > 100, "{held} gaps held");
        let mut reused = 0;
        for step in 0..8i64 {
            // A short track on the top layer between the parts and the
            // grid: nothing on the inner layer changes.
            let (x, net) = (3_000_000 + step * 5_000_000, [&a, &b][(step % 2) as usize]);
            files.insert(
                format!("boards/b/tracks/t{}.json", step % 3),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[{x},16000000],[{},16000000]],"width_nm":150000}}"#,
                    x + 2_000_000
                ),
            );
            let last = live.check().gaps.clone();
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            assert!(
                live.update(&p, bf).unwrap() == Update::Edited,
                "step {step}"
            );
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {step}");
            let now = &live.check().gaps;
            if let Some(what) = now.differs_from(&fresh.gaps) {
                panic!("step {step}: {what} aren't a rebuild's");
            }
            assert_eq!(now.entries(), fresh.gaps.entries(), "step {step}");
            // The inner layer's entries are the last check's, unwalked.
            assert!(
                now.shared_with(&last) > 0,
                "step {step}: every entry walked"
            );
            reused += now.reused;
        }
        assert!(reused > 8 * 20, "{reused} gaps reused over 8 edits");
    }

    /// A pad's hole plated or not by an edit of its footprint is asked
    /// another distance: tracks between the two distances from the holes'
    /// walls are found while they are plated and not after, as a rebuild
    /// finds them.
    #[test]
    fn a_hole_plated_or_not_by_an_edit_is_judged_as_a_rebuild() {
        use crate::board::shapes::tests::placed_on;
        use crate::error::Code;
        use crate::footprint::{Drill, PadKind};
        // The pads whose bit is set are plated, the others not.
        let board = |plated: u64, files: &[(String, String)]| {
            let (d, mut p, _) = placed_on(4, files);
            let mut i = 0;
            for lib in Arc::make_mut(&mut p.libraries).values_mut().flatten() {
                for fp in lib.footprints.values_mut() {
                    for pad in fp.item.as_mut().unwrap().pads.values_mut() {
                        pad.drill = Some(Drill::Round {
                            diameter_nm: 300_000,
                            offset: Default::default(),
                        });
                        pad.kind = match plated >> (i % 64) & 1 {
                            1 => PadKind::Through,
                            _ => PadKind::Npth,
                        };
                        i += 1;
                    }
                }
            }
            (d, p)
        };
        let (_d0, p0) = board(!0, &[]);
        let id = p0.boards.keys().next().unwrap().clone();
        let nets = nets_of(&p0);
        // A short track 240 µm above every pad's hole wall, and vias enough
        // that the parts are the smaller part of the board: an edit of more
        // than half is judged whole.
        let mut files = Vec::new();
        for (i, pd) in drc::check(&p0, &p0.boards[&id])
            .unwrap()
            .shapes
            .pads
            .iter()
            .enumerate()
        {
            let y = pd.at.y + 150_000 + 240_000 + 50_000;
            files.push((
                format!("boards/b/tracks/t{i}.json"),
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"bottom","net":"{}","points":[[{},{y}],[{},{y}]],"width_nm":100000}}"#,
                    nets[0],
                    pd.at.x - 50_000,
                    pd.at.x + 50_000,
                ),
            ));
        }
        for i in 0..20i64 {
            files.push((
                format!("boards/b/vias/g{i}.json"),
                format!(
                    r#"{{"format":1,"kind":"ryueda.via","net":"{}","at":[{},30000000],"drill_nm":300000,"diameter_nm":500000}}"#,
                    nets[(i % 2) as usize],
                    3_000_000 + i * 2_000_000,
                ),
            ));
        }
        let (_d, p) = board(0, &files);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let mut counts = Vec::new();
        for (step, bits) in [!0, 0, 0x5555, 0xaaaa].into_iter().enumerate() {
            let (_d, p) = board(bits, &files);
            let bf = &p.boards[&id];
            assert_eq!(live.update(&p, bf).unwrap(), Update::Edited, "step {step}");
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {step}");
            let near = |f: &&drc::Finding| f.code == Code::DrcHoleClearance;
            counts.push(live.check().findings.iter().filter(near).count());
        }
        assert!(
            counts[0] > counts[2] && counts[2] > counts[1],
            "{counts:?} found: all plated, none, half, the other half"
        );
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "a rebuild a step; run in release")]
    fn a_pours_first_gaps_are_held() {
        use crate::board::file::CopperLayer;
        use crate::board::shapes::tests::placed_on;
        let (_d0, p0, id) = placed_on(4, &[]);
        let a = crate::board::shapes::tests::a_net(&p0);
        let base = drc::check(&p0, &p0.boards[&id]).unwrap();
        let b = base
            .shapes
            .pads
            .iter()
            .filter_map(|p| p.net.clone())
            .find(|n| *n != a)
            .expect("two nets");
        let pour = |net: &str, layer| {
            let mut p = crate::board::pour::Pour::whole(net, layer);
            p.clearance_nm = Some(60_000);
            crate::doc::to_string(&p, crate::board::file::POUR_KIND, 1)
        };
        let mut files: std::collections::BTreeMap<String, String> = [
            (
                "boards/b/pours/p1.json".to_owned(),
                pour(&a, CopperLayer::Top),
            ),
            (
                "boards/b/pours/p2.json".to_owned(),
                pour(&b, CopperLayer::Inner(1)),
            ),
        ]
        .into_iter()
        .collect();
        let list: Vec<(String, String)> = files.clone().into_iter().collect();
        let (_d1, p1, _) = placed_on(4, &list);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let empty = live.check().gaps.empty();
        let before = live.check().gaps.summary();
        assert!(empty > 0, "every entry holds a gap already: {before}");
        // The inner pour has nothing of its net to join until a via of
        // its net comes: its fill, and the top pour's cut about the via,
        // give entries their first gaps. A track then edits beside them.
        let edits = [
            (
                "boards/b/vias/v1.json",
                format!(
                    r#"{{"format":1,"kind":"ryueda.via","net":"{b}","at":[25000000,30000000],"drill_nm":300000,"diameter_nm":600000}}"#
                ),
            ),
            (
                "boards/b/tracks/t1.json",
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{a}","points":[[5000000,40000000],[9000000,40000000]],"width_nm":150000}}"#
                ),
            ),
        ];
        for (step, (path, text)) in edits.into_iter().enumerate() {
            files.insert(path.to_owned(), text);
            let list: Vec<(String, String)> = files.clone().into_iter().collect();
            let (_d, p, _) = placed_on(4, &list);
            let bf = &p.boards[&id];
            assert!(
                live.update(&p, bf).unwrap() == Update::Edited,
                "step {step}"
            );
            let fresh = drc::check(&p, bf).unwrap();
            assert_eq!(said(live.check()), said(&fresh), "step {step}");
            if let Some(what) = live.check().gaps.differs_from(&fresh.gaps) {
                panic!("step {step}: {what} aren't a rebuild's");
            }
        }
        assert!(
            live.check().gaps.empty() < empty,
            "no entry got its first gap: {before}; now {}",
            live.check().gaps.summary()
        );
    }

    /// Every rule runs, in a check built whole and in an edit's (plan 1478
    /// addendum 8): main's merge grew the rules past their profile names,
    /// and the five beyond them ran in neither, so nothing compared told.
    #[test]
    fn every_rule_runs_whole_and_in_an_edit() {
        let (_d, p, id) = placed();
        let all = drc::RULES_LEN;
        drc::check(&p, &p.boards[&id]).unwrap();
        assert_eq!(drc::RULES_RAN.get(), all, "a rebuild");
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let base = drc::check(&p, &p.boards[&id]).unwrap();
        let pad = base.shapes.pads.iter().find(|x| x.net.is_some()).unwrap();
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{}","points":[[{},{}],[{},{}]],"width_nm":150000}}"#,
            pad.net.as_deref().unwrap(),
            pad.at.x,
            pad.at.y,
            pad.at.x + 2_000_000,
            pad.at.y
        );
        let (_d1, p1, _) = placed_with(&[("boards/b/tracks/e1.json".into(), track)]);
        drc::RULES_RAN.set(0);
        assert!(live.update(&p1, &p1.boards[&id]).unwrap() == Update::Edited);
        assert_eq!(drc::RULES_RAN.get(), all, "an edit");
    }

    #[test]
    fn a_via_in_pad_is_kept_by_an_edit_elsewhere() {
        let (_d, p, id) = placed();
        let base = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let pad = base
            .shapes
            .pads
            .iter()
            .find(|x| x.net.is_some() && x.top != x.bottom)
            .unwrap();
        let via = format!(
            r#"{{"format":1,"kind":"ryueda.via","net":"{}","at":[{},{}],"drill_nm":300000,"diameter_nm":600000}}"#,
            pad.net.as_deref().unwrap(),
            pad.at.x,
            pad.at.y
        );
        let (_d1, p1, _) = placed_with(&[("boards/b/vias/v1.json".into(), via.clone())]);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        assert!(
            live.check()
                .findings
                .iter()
                .any(|f| f.code == crate::error::Code::DrcViaInPad),
            "{:?}",
            live.check().findings
        );
        let net = crate::board::shapes::tests::a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[1500000,1000000]],"width_nm":250000}}"#
        );
        let (_d2, p2, _) = placed_with(&[
            ("boards/b/vias/v1.json".into(), via),
            ("boards/b/tracks/t1.json".into(), track),
        ]);
        let before: Vec<Arc<crate::board::drc::Finding>> = live
            .check()
            .raw
            .iter()
            .filter(|f| f.code == crate::error::Code::DrcViaInPad)
            .cloned()
            .collect();
        assert!(!before.is_empty());
        // The public findings' own buffers, to see them moved, not copied.
        let bufs = |c: &drc::BoardCheck| -> Vec<usize> {
            c.findings
                .iter()
                .filter(|f| f.code == crate::error::Code::DrcViaInPad)
                .map(|f| f.message.as_ptr() as usize)
                .collect()
        };
        let was_bufs = bufs(live.check());
        let was_out: Vec<Arc<drc::Finding>> = live
            .check()
            .out
            .iter()
            .filter(|f| f.code == crate::error::Code::DrcViaInPad)
            .cloned()
            .collect();
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        assert_eq!(bufs(live.check()), was_bufs, "kept findings were copied");
        let now_out: Vec<&Arc<drc::Finding>> = live
            .check()
            .out
            .iter()
            .filter(|f| f.code == crate::error::Code::DrcViaInPad)
            .collect();
        assert_eq!(now_out.len(), was_out.len());
        assert!(now_out.iter().zip(&was_out).all(|(a, b)| Arc::ptr_eq(a, b)));
        let by_ptr: Vec<drc::Finding> = live.check().out.iter().map(|f| (**f).clone()).collect();
        assert!(live.check().findings == by_ptr);
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(said(live.check()), said(&fresh));
        // Kept, not copied: the very findings the last check held (21.C).
        let after: Vec<&Arc<crate::board::drc::Finding>> = live
            .check()
            .raw
            .iter()
            .filter(|f| f.code == crate::error::Code::DrcViaInPad)
            .collect();
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(&before) {
            assert!(Arc::ptr_eq(a, b), "{a:?} was made again");
        }
    }

    /// ryueda 15.B: a via's net changed alone sets its pads' claims and
    /// resolves nothing again, and says what a rebuild says, there and
    /// back.
    #[test]
    fn a_via_whose_net_alone_changed_is_a_rebuild() {
        let (_d, p, id) = placed();
        let base = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let pad = base.shapes.pads.iter().find(|x| x.net.is_some()).unwrap();
        let (net, at) = (pad.net.clone().unwrap(), pad.at);
        let other = base
            .shapes
            .pads
            .iter()
            .filter_map(|x| x.net.clone())
            .find(|n| *n != net)
            .unwrap();
        // A via on the pad, so its hole joins the pad's copper.
        let via = |n: &str| {
            format!(
                r#"{{"format":1,"kind":"ryueda.via","net":"{n}","at":[{},{}],"drill_nm":300000,"diameter_nm":600000}}"#,
                at.x, at.y
            )
        };
        // A stub wholly inside the hole makes it hard, so the via's pads
        // resolve: a re-net that edited them would resolve them again.
        let stub = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"bottom","net":"{net}","points":[[{},{}],[{},{}]],"width_nm":40000}}"#,
            at.x,
            at.y,
            at.x + 50_000,
            at.y
        );
        let (_d1, p1, _) = placed_with(&[
            ("boards/b/vias/v1.json".into(), via(&net)),
            ("boards/b/tracks/s1.json".into(), stub.clone()),
        ]);
        let (_d2, p2, _) = placed_with(&[
            ("boards/b/vias/v1.json".into(), via(&other)),
            ("boards/b/tracks/s1.json".into(), stub),
        ]);
        let mut live = Live::build(&p1, &p1.boards[&id]).unwrap();
        let c = &live.check().conn.copper;
        assert!(
            (0..c.layers().len()).any(|l| !c.hard_holes(l).is_empty()),
            "no hard hole"
        );
        let resolves = c.resolves();
        for q in [&p2, &p1] {
            assert_eq!(live.update(q, &q.boards[&id]).unwrap(), Update::Edited);
            let fresh = crate::board::drc::check(q, &q.boards[&id]).unwrap();
            assert_eq!(said(live.check()), said(&fresh));
        }
        assert_eq!(
            live.check().conn.copper.resolves(),
            resolves,
            "a net changed resolved copper again"
        );
    }

    #[test]
    fn an_edit_judges_only_what_it_dirtied_and_says_what_a_rebuild_says() {
        let (_d, p, id) = placed();
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        let net = crate::board::shapes::tests::a_net(&p);
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{net}","points":[[1000000,1000000],[1500000,1000000]],"width_nm":10}}"#
        );
        let (_d2, p2, _) = placed_with(&[("boards/b/tracks/t1.json".into(), track)]);
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        let judged = live
            .dirty
            .as_ref()
            .unwrap()
            .judged
            .load(std::sync::atomic::Ordering::Relaxed);
        let s = &live.check().shapes;
        let objects = s.pads.len() + s.tracks.len() + s.vias.len() + s.holes.len();
        assert!(
            judged > 0 && judged * 2 < objects,
            "{judged} judged of {objects} objects"
        );
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert!(
            fresh
                .findings
                .iter()
                .any(|f| f.code == crate::error::Code::DrcTrackWidth)
        );
        assert_eq!(said(live.check()), said(&fresh));
    }

    /// ryueda #2323: how wide a hole a via cuts in a layer is by every pour
    /// there, so a small pour far off, given another clearance or net,
    /// changes which vias a controlled track's void names; so does a via
    /// moved within that hole's reach of the track, well past the reference
    /// planes' distance. The unit test in `controlled` passes without that
    /// reach, and the seeded session property meets it only by chance.
    #[test]
    fn a_voids_vias_follow_a_far_pours_terms_and_a_vias_move_as_a_rebuild() {
        use crate::board::file::{Contour, CopperLayer, Op, POUR_KIND};
        use crate::board::pour::{Islands, Pour};
        // GND controlled, so a track of it needs its reference plane.
        let project = || {
            crate::netlist::tests::project(&[(
                "rails/gnd.json",
                serde_json::json!({"format": 1, "kind": "ryueda.rail", "name": "GND",
                                   "impedance": "50 Ohm"}),
            )])
        };
        let (_d, p) = project();
        let design = crate::netlist::one_design(&p, None).unwrap();
        let nets: std::collections::BTreeSet<String> = crate::board::occ::occurrences(&p, &design)
            .unwrap()
            .1
            .iter()
            .flat_map(|o| o.nets.values().cloned())
            .collect();
        let (gnd, others): (Vec<String>, Vec<String>) =
            nets.into_iter().partition(|n| n.contains("gnd"));
        let [gnd, a, b] = [&gnd[0], &others[0], &others[1]];
        // The track's layer below holds only a pour some 28 mm off, and a
        // via 3 mm from the track or 10 mm.
        let board = |net: &str, clearance: i64, y: i64| {
            let mut pour = Pour::whole(net, CopperLayer::Inner(1));
            pour.whole = false;
            pour.contour = Some(Contour {
                start: [43_000_000, 43_000_000],
                edges: [
                    [46_000_000, 43_000_000],
                    [46_000_000, 46_000_000],
                    [43_000_000, 46_000_000],
                    [43_000_000, 43_000_000],
                ]
                .map(|to| Op::Line { to })
                .to_vec(),
            });
            pour.islands = Islands::Keep;
            pour.clearance_nm = Some(clearance);
            let files = [
                (
                    "boards/b/pours/far.json".to_owned(),
                    crate::doc::to_string(&pour, POUR_KIND, 1),
                ),
                (
                    "boards/b/tracks/t.json".to_owned(),
                    format!(
                        r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{gnd}","points":[[5000000,30000000],[15000000,30000000]],"width_nm":300000}}"#
                    ),
                ),
                (
                    "boards/b/vias/v.json".to_owned(),
                    format!(
                        r#"{{"format":1,"kind":"ryueda.via","net":"{a}","at":[10000000,{y}],"drill_nm":300000,"diameter_nm":600000}}"#
                    ),
                ),
            ];
            let (dir, p) = project();
            let (dir, mut p, id) = crate::board::shapes::tests::placed_in(dir, p, 4, &files);
            // A stackup whose dielectrics say their permittivity.
            let b = p.boards.get_mut(&id).unwrap();
            b.board.item.as_mut().unwrap().stackup = Some(crate::board::preset::jlc_4l_stackup());
            (dir, p, id)
        };
        let by = |c: &drc::BoardCheck| -> Vec<serde_json::Value> {
            (c.findings.iter())
                .filter(|f| f.code == crate::error::Code::DrcReferenceVoid)
                .map(|f| f.details["by"].clone())
                .collect()
        };
        let (named, none) = (serde_json::json!(["b:via/v"]), serde_json::json!([]));
        let (_d, p, id) = board(b, 200_000, 33_000_000);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        assert_eq!(
            by(live.check()),
            std::slice::from_ref(&none),
            "too far for this pour"
        );
        for (what, net, clearance, y, want) in [
            ("a wider clearance", b, 5_000_000, 33_000_000, &named),
            ("the via's own net", a, 5_000_000, 33_000_000, &none),
            ("another net again", b, 5_000_000, 33_000_000, &named),
            ("the via moved off", b, 5_000_000, 40_000_000, &none),
            ("the via moved back", b, 5_000_000, 33_000_000, &named),
            ("a narrower clearance", b, 200_000, 33_000_000, &none),
        ] {
            let (_d, p, _) = board(net, clearance, y);
            let update = live.update(&p, &p.boards[&id]).unwrap();
            assert_eq!(update, Update::Edited, "{what}");
            let fresh = drc::check(&p, &p.boards[&id]).unwrap();
            assert_eq!(
                by(&fresh),
                std::slice::from_ref(want),
                "{what}: a fresh check"
            );
            assert_eq!(
                by(live.check()),
                std::slice::from_ref(want),
                "{what}: a warm one"
            );
            assert_eq!(said(live.check()), said(&fresh), "{what}");
        }
    }

    /// #2393: a controlled track's reference is the nearest plane, and what
    /// makes a layer one (its pours, its tracks) is the board's own copper:
    /// an edit that changes it moves the reference, warm as fresh.
    #[test]
    fn a_reference_follows_what_the_layers_carry_as_a_rebuild() {
        use crate::board::file::CopperLayer;
        use crate::board::pour::{Islands, Pour};
        let project = || {
            crate::netlist::tests::project(&[(
                "rails/gnd.json",
                serde_json::json!({"format": 1, "kind": "ryueda.rail", "name": "GND",
                                   "impedance": "50 Ohm"}),
            )])
        };
        let (_d, p) = project();
        let design = crate::netlist::one_design(&p, None).unwrap();
        let nets: std::collections::BTreeSet<String> = crate::board::occ::occurrences(&p, &design)
            .unwrap()
            .1
            .iter()
            .flat_map(|o| o.nets.values().cloned())
            .collect();
        let gnd = nets.iter().find(|n| n.contains("gnd")).unwrap();
        let other = nets.iter().find(|n| !n.contains("gnd")).unwrap();
        // GND on top; whole pours of it on `poured`, a track of another net
        // on each of `traced`.
        let board = |poured: &[u8], traced: &[u8]| {
            let track = |net: &str, layer: &str, y: i64| {
                format!(
                    r#"{{"format":1,"kind":"ryueda.track","layer":"{layer}","net":"{net}","points":[[5000000,{y}],[15000000,{y}]],"width_nm":300000}}"#
                )
            };
            let mut files = vec![(
                "boards/b/tracks/t.json".to_owned(),
                track(gnd, "top", 30_000_000),
            )];
            for l in poured {
                let mut pour = Pour::whole(gnd, CopperLayer::Inner(*l));
                pour.islands = Islands::Keep;
                files.push((
                    format!("boards/b/pours/p{l}.json"),
                    crate::doc::to_string(&pour, crate::board::file::POUR_KIND, 1),
                ));
            }
            for l in traced {
                files.push((
                    format!("boards/b/tracks/in{l}.json"),
                    track(other, &format!("in{l}"), 40_000_000),
                ));
            }
            let (dir, p) = project();
            let (dir, mut p, id) = crate::board::shapes::tests::placed_in(dir, p, 4, &files);
            let b = p.boards.get_mut(&id).unwrap();
            b.board.item.as_mut().unwrap().stackup = Some(crate::board::preset::jlc_4l_stackup());
            (dir, p, id)
        };
        let voids = |c: &drc::BoardCheck| -> Vec<String> {
            (c.findings.iter())
                .filter(|f| f.code == crate::error::Code::DrcReferenceVoid)
                .map(|f| f.details["reference"].as_str().unwrap().to_owned())
                .collect()
        };
        let height = |c: &drc::BoardCheck| match c.rules.lines[0] {
            Ok(ryu_board::impedance::Geometry::Microstrip { h, .. }) => h,
            ref x => panic!("{x:?}"),
        };
        // jlc-4l's: 0.2104 mm to in1; past it, its 15.2 um and the core.
        let (near, past) = (210_400.0, 210_400.0 + 15_200.0 + 1_065_000.0);
        let (_d, p, id) = board(&[1, 2], &[]);
        let mut live = Live::build(&p, &p.boards[&id]).unwrap();
        for (what, poured, traced, refs, h, void) in [
            ("two planes", &[1u8, 2][..], &[][..], 1, near, &[][..]),
            ("in1 carries tracks", &[2], &[1], 2, past, &[]),
            ("in1 poured round them", &[1, 2], &[1], 1, near, &[]),
            ("in1 has nothing yet", &[2], &[], 1, near, &["in1"]),
            ("no plane drawn", &[], &[1], 2, past, &["in2"]),
        ] {
            let (_d, p, _) = board(poured, traced);
            live.update(&p, &p.boards[&id]).unwrap();
            let fresh = drc::check(&p, &p.boards[&id]).unwrap();
            assert_eq!(fresh.rules.refs[0], [None, Some(refs)], "{what}");
            assert_eq!(height(&fresh), h, "{what}");
            assert_eq!(voids(&fresh), void, "{what}");
            assert_eq!(live.check().rules.refs, fresh.rules.refs, "{what}");
            assert_eq!(said(live.check()), said(&fresh), "{what}");
        }
    }
}
