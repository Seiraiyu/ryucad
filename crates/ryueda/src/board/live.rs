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
    /// Always set but during an update, which takes it.
    check: Option<Arc<BoardCheck>>,
    /// The hash of what, when it changes, rebuilds from nothing.
    rules_key: [u8; 32],
    /// What the last update changed; `None` after a build.
    pub dirty: Option<drc::Dirty>,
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
            pieces,
            check: Some(check),
            rules_key: rules_key(p, b),
            dirty: None,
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
            off: c.off.clone(),
            notes: c.notes.clone(),
        };
        Live {
            pieces: self.pieces.clone(),
            check: Some(Arc::new(check)),
            rules_key: self.rules_key,
            dirty: self.dirty.clone(),
        }
    }

    /// The board's check as it stands.
    pub fn check(&self) -> &Arc<BoardCheck> {
        self.check.as_ref().expect("a live board has its check")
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
        let s = Arc::new(shapes::assemble(p, b, &pieces, &self.check().shapes.pours)?);
        drop(stage);
        // A moved outline (a part's edge cut, ryueda 9.A) changes every
        // edge finding, which are scoped: rebuild.
        if s.outline != self.check().shapes.outline || s.edges != self.check().shapes.edges {
            let pours = self.check().shapes.pours.clone();
            let old = std::mem::replace(self, Live::build_over(p, b, &pours)?);
            return Ok((Update::Rebuilt, Some(old)));
        }
        let same = pieces.by.len() == self.pieces.by.len()
            && pieces
                .by
                .iter()
                .zip(self.pieces.by.iter())
                .all(|((k, (h, _)), (j, (g, _)))| k == j && h == g)
            && s.pours == self.check().shapes.pours;
        if same {
            // The copper and the shapes held, but the whole-board rules
            // read the design too (unplaced parts, constraints): they run
            // again, and the scoped rules keep every finding, judging an
            // empty dirty set (a review of 7.E found a component added
            // to the schematic left `board_unplaced` stale).
            let _stage = crate::profile::stage("live.recheck");
            let old = self.check().clone();
            let dirty = drc::Dirty::default();
            let c = drc::check_with(
                p,
                b,
                old.shapes.clone(),
                old.conn.clone(),
                Some((old.raw.as_slice(), &dirty)),
            )?;
            let moved = c.findings != old.findings;
            self.check = Some(Arc::new(c));
            self.pieces = pieces;
            self.dirty = Some(dirty);
            return Ok((if moved { Update::Edited } else { Update::Same }, None));
        }
        let board = b.id.to_string();
        let old_shapes = self.check().shapes.clone();
        // The copper is edited in place only when nothing else holds it.
        let old = self.check.take().expect("a live board has its check");
        let taken = Arc::try_unwrap(old).ok().and_then(|c| {
            let raw = c.raw;
            Arc::try_unwrap(c.conn).ok().map(|conn| (conn, raw))
        });
        let stage = crate::profile::stage("live.apply");
        let delta = super::connect::Delta {
            was: &self.pieces,
            now: &pieces,
            old_pours: &old_shapes.pours,
        };
        // A board leaving unused via or pad copper out (ryueda 22.B)
        // carries its layout from the assembled shapes, not the pieces':
        // a track's edit can flash another object's copper, and the
        // pieces hold it before `flash`.
        let delta = (!flashing(&s) && !flashing(&old_shapes)).then_some(&delta);
        let applied = taken.and_then(|(mut conn, raw)| {
            conn.apply_delta(&board, &s, delta)
                .map(|ch| (conn, raw, ch))
        });
        match applied {
            Some((conn, raw, changed)) => {
                drop(stage);
                let stage = crate::profile::stage("live.dirty");
                let dirty = dirty_of(
                    &board,
                    &conn.built,
                    &self.pieces,
                    &pieces,
                    &old_shapes,
                    &s,
                    changed,
                );
                // An edit that dirties most of the board is judged whole:
                // no slower, and the edit path stays for small edits.
                let most = 2 * dirty.objs.len() > pieces.by.len().max(1);
                let prev = (!most).then_some((raw.as_slice(), &dirty));
                drop(stage);
                let _stage = crate::profile::stage("live.check");
                self.check = Some(Arc::new(drc::check_with(p, b, s, Arc::new(conn), prev)?));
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

/// The dirty set of an update: the copper's changes, every object whose
/// piece changed (new, gone or hashed differently), and the references
/// of those objects in the old shapes and the new.
fn dirty_of(
    board: &str,
    built: &super::layout::Built,
    was: &Pieces,
    now: &Pieces,
    old: &super::shapes::BoardShapes,
    new: &super::shapes::BoardShapes,
    changed: super::connect::Changed,
) -> drc::Dirty {
    use super::shapes::Obj;
    let mut d = drc::Dirty {
        keys: changed.keys,
        refs: changed.refs,
        ..drc::Dirty::default()
    };
    for (k, (h, _)) in &now.by {
        if was.by.get(k).is_none_or(|(g, _)| g != h) {
            d.objs.insert(k.clone());
        }
    }
    for k in was.by.keys() {
        if !now.by.contains_key(k) {
            d.objs.insert(k.clone());
        }
    }
    for s in [old, new] {
        for o in &d.objs {
            match o {
                Obj::Placement(r) => {
                    d.refs.extend(
                        s.pads
                            .iter()
                            .filter(|x| &x.occurrence == r)
                            .map(|x| x.reference.clone()),
                    );
                    d.refs.extend(
                        s.courtyards
                            .iter()
                            .filter(|x| &x.occurrence == r)
                            .map(|x| x.owner.clone()),
                    );
                    d.refs.extend(
                        s.keepouts
                            .iter()
                            .filter(|x| x.part.as_deref() == Some(r.as_str()))
                            .map(|x| x.reference.clone()),
                    );
                    d.refs.extend(
                        s.copper_graphics
                            .iter()
                            .filter(|x| &x.occurrence == r)
                            .map(|x| x.reference.clone()),
                    );
                    d.refs.extend(s.holes.iter().filter(|x| matches!(&x.of, super::shapes::HoleOf::Pad { occ, .. } if occ == r)).map(|x| x.owner.clone()));
                }
                Obj::Track(_) | Obj::Via(_) | Obj::Hole(_) | Obj::Drawing(_) => {}
                Obj::Keepout(id) => {
                    d.refs.extend(
                        s.keepouts
                            .iter()
                            .filter(|x| x.reference.ends_with(&format!(":keepout/{id}")))
                            .map(|x| x.reference.clone()),
                    );
                }
            }
        }
    }
    // Vias and pads whose flashed copper moved with no edit of their own
    // (ryueda 22.B): their rings and minimums are judged again. Only a
    // board leaving unused copper out has any.
    if flashing(old) || flashing(new) {
        let was_v: std::collections::HashMap<_, _> =
            old.vias.iter().map(|v| (&v.id, &v.layers)).collect();
        for v in &new.vias {
            if was_v.get(&v.id).is_none_or(|l| **l != v.layers) {
                d.refs.insert(format!("{board}:via/{}", v.id));
            }
        }
        let was_p: std::collections::HashMap<_, _> =
            old.pads.iter().map(|p| (&p.reference, &p.layers)).collect();
        for p in &new.pads {
            if was_p.get(&p.reference).is_none_or(|l| **l != p.layers) {
                d.refs.insert(p.reference.clone());
            }
        }
    }
    for o in &d.objs {
        match o {
            Obj::Track(id) => d.refs.insert(format!("{board}:track/{id}")),
            Obj::Via(id) => d.refs.insert(format!("{board}:via/{id}")),
            Obj::Hole(id) => d.refs.insert(format!("{board}:hole/{id}")),
            Obj::Drawing(id) => d.refs.insert(format!("{board}:drawing/{id}")),
            Obj::Keepout(id) => d.refs.insert(format!("{board}:keepout/{id}")),
            Obj::Placement(_) => false,
        };
    }
    // Every layout key a dirty reference names: a pair rule asks the
    // copper about all of a reference's keys (a pad on each layer, a via
    // on each of its span).
    let scope = drc::Scope::Dirty(&d);
    let widen: Vec<super::layout::Key> = built
        .layout
        .items
        .keys()
        .chain(built.layout.holes.keys())
        .filter(|k| !d.keys.contains(*k) && scope.reference(&built.reference(k)))
        .cloned()
        .collect();
    d.keys.extend(widen);
    d
}

/// Whether a board leaves some via's or pad's unused copper out.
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
    if let Ok(f) = &b.board.item {
        h.update(serde_json::to_string(f).unwrap_or_default().as_bytes());
        if let Some(pr) = super::preset::resolve(p, &f.preset) {
            h.update(serde_json::to_string(&*pr).unwrap_or_default().as_bytes());
        }
        if let Ok(n) = crate::netlist::flattened(p, &f.design) {
            for x in &n.nets {
                h.update(format!("{}={:?};", x.id, x.class).as_bytes());
            }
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
        "{}\n{:?}\n{:?}\n{}",
        serde_json::to_string(&c.findings).unwrap_or_default(),
        c.conn.copper.islands(),
        c.conn.copper.uncertain(),
        fills.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::tests::{placed, placed_with};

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
        assert_eq!(live.update(&p2, &p2.boards[&id]).unwrap(), Update::Edited);
        let fresh = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        assert_eq!(said(live.check()), said(&fresh));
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
}
