//! The Drawings tile: what the window asks the daemon for it (an `impl Workspace`
//! block) and, from 27.F's Task 7 on, what it does with the answers.
//! Its fields live on `core::drawings::Tile`.

use super::*;
use crate::core::drawings::DimensionForm;

impl Workspace {
    /// Opens the Drawings tile on `part` (else the first part shown),
    /// reading its drawings the first time or when the part changes.
    pub fn show_drawings(&mut self, part: Option<&str>) {
        let part = part
            .map(str::to_owned)
            .or_else(|| self.drawings.part.clone())
            .or_else(|| self.model.shown().first().map(|p| p.to_string()));
        let Some(part) = part else { return };
        let fresh = !self.drawings.open || self.drawings.part.as_deref() != Some(&part);
        self.drawings.open = true;
        if fresh {
            self.drawings = crate::core::drawings::Tile {
                open: true,
                part: Some(part),
                ..Default::default()
            };
            self.read_drawing_list();
        }
    }

    /// Reads every part's drawings again, for the tree's rows: one
    /// reading on its way at a time (#849).
    pub fn read_drawn(&mut self) {
        if self.drawings.drawn_waiting {
            self.drawings.drawn_again = true;
            return;
        }
        self.drawings.drawn_waiting = true;
        self.send(
            Request::DrawingList { part: None },
            Route::Drawings(drawings::Asked::DrawingsAll),
        );
    }

    /// A drawing chosen from its tree row or the palette: its part shown
    /// if it isn't (#780), so File > Export… offers the drawing on
    /// screen, and the Drawings tile opened on it, its first sheet shown.
    pub fn open_drawing(&mut self, part: &str, drawing: &str) {
        self.show_part(part);
        self.show_drawings(Some(part));
        self.drawings.chosen = None;
        self.drawings.finding = None;
        self.drawings.sheet = None;
        self.drawings.camera = None;
        self.drawings.want = Some(drawing.to_owned());
        if self.drawings.list.is_some() {
            self.read_drawing_sheet();
        }
        self.wants_tile = Some("drawings");
    }

    pub(super) fn read_drawing_list(&mut self) {
        let Some(part) = self.drawings.part.clone() else {
            return;
        };
        if self.drawings.list_waiting {
            self.drawings.list_again = true;
            return;
        }
        self.drawings.list_waiting = true;
        self.send(
            Request::DrawingList {
                part: Some(part.clone()),
            },
            Route::Drawings(drawings::Asked::DrawingList(part)),
        );
    }

    /// Shows `drawing`'s `sheet` in the Drawings tile.
    pub fn choose_drawing(&mut self, drawing: &str, sheet: &str) {
        let same = self
            .drawings
            .chosen
            .as_ref()
            .is_some_and(|(d, k)| d == drawing && k == sheet);
        self.drawings.chosen = Some((drawing.to_owned(), sheet.to_owned()));
        if !same {
            self.drawings.camera = None;
            self.drawings.choose(None);
            self.drawings.finding = None;
            self.drawings.sheet = None;
        }
        self.read_drawing_sheet();
    }

    /// Reads the chosen sheet again (`drawing.get --items`), at the
    /// revision forms read: a person's draft in Annotate.
    pub(super) fn read_drawing_sheet(&mut self) {
        let (Some(part), Some((drawing, sheet))) =
            (self.drawings.part.clone(), self.drawings.first_choice())
        else {
            return;
        };
        self.drawings.chosen = Some((drawing.clone(), sheet.clone()));
        self.drawings.loading = true;
        let req = Request::DrawingGet {
            part: part.clone(),
            drawing: drawing.clone(),
            rev: self.form_rev(),
            sheet: Some(sheet.clone()),
            items: true,
        };
        self.send(
            req,
            Route::Drawings(drawings::Asked::DrawingSheet(part, drawing, sheet)),
        );
    }

    /// Writes `ops` to the shown drawing, guarded by the part's revision
    /// it was built at: a drag's or the form's one write (`form`, as it
    /// was then).
    pub(super) fn write_drawing(&mut self, ops: Value, form: Option<Box<DimensionForm>>) {
        let Some(s) = &self.drawings.sheet else {
            return;
        };
        let req = Request::DrawingEdit {
            part: s.part.clone(),
            drawing: s.drawing.clone(),
            ops: ops.clone(),
            expected_revision: s.revision.clone(),
        };
        self.drawings.wrote = Some(crate::core::drawings::Wrote {
            part: s.part.clone(),
            drawing: s.drawing.clone(),
            ops: ops.clone(),
            file: s.file.clone(),
            revision: s.revision.clone(),
            refused: false,
            form,
            saved_at: None,
        });
        self.drawings.saving = true;
        self.drawings.error = None;
        self.send(req, Route::Drawings(drawings::Asked::DrawingWrite));
    }

    /// Whether a drag or an Apply may write now. One write at a time: a
    /// second would be refused by the first's own revision, or take its
    /// place where a refused one is made again (#2540). Says so if not.
    fn may_write(&mut self) -> bool {
        let writing = self.drawings.writing();
        self.drawings.note = writing.then(|| {
            "The last change to the drawing is still being saved, so this one wasn't made. \
             Make it again in a moment"
                .into()
        });
        !writing
    }

    /// A drag of what was picked on the sheet, let go `d` mm from where it
    /// started: one `drawing.edit`, or a note saying why none.
    pub fn drag_drawing(&mut self, pick: &crate::core::drawings::Pick, d: [f64; 2]) {
        let Some(s) = &self.drawings.sheet else {
            return;
        };
        match crate::core::drawings::drag_ops(s, pick, d) {
            Ok(ops) => {
                if self.may_write() {
                    self.write_drawing(ops, None);
                }
            }
            Err(why) => self.drawings.note = Some(why.to_owned()),
        }
    }

    /// Writes the Drawings tile's dimension form as typed.
    pub fn save_drawing_dimension(&mut self) {
        let Some(f) = &self.drawings.form else { return };
        match f.op() {
            Ok(op) => {
                let sent = Some(Box::new(f.clone()));
                if self.may_write() {
                    self.write_drawing(json!([op]), sent);
                }
            }
            Err(why) => self.drawings.note = Some(why),
        }
    }
}

/// What one of this sub-state's requests was for (design 541,
/// "Typed handles"): `Workspace::answer` routes its answer here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Asked {
    /// The Drawings tile's list of this part's drawings.
    DrawingList(String),
    /// Every part's drawings, for the tree.
    DrawingsAll,
    /// The Drawings tile's sheet: part, drawing and sheet asked for.
    DrawingSheet(String, String, String),
    /// A drag or form of the Drawings tile written.
    DrawingWrite,
}

impl crate::core::drawings::Tile {
    /// Takes the answer to one of this sub-state's requests (design
    /// 541, "Typed handles"); what it does elsewhere goes in `fx`.
    pub(super) fn answer(&mut self, why: Asked, answer: Result<Answer>, fx: &mut Effects) {
        let (drawn, list) = (
            matches!(why, Asked::DrawingsAll),
            matches!(why, Asked::DrawingList(_)),
        );
        self.answer_one(why, answer, fx);
        if drawn {
            self.drawn_waiting = false;
            if std::mem::take(&mut self.drawn_again) {
                fx.then(Then::ReadDrawn);
            }
        }
        if list {
            self.list_waiting = false;
            if std::mem::take(&mut self.list_again) {
                fx.then(Then::ReadDrawingList);
            }
        }
    }

    /// What was asked for may never be answered (#849).
    pub(super) fn on_lost(&mut self) {
        self.wrote = None;
        self.saving = false;
        self.loading = false;
        self.drawn_waiting = false;
        self.drawn_again = false;
        self.list_waiting = false;
        self.list_again = false;
    }

    fn answer_one(&mut self, why: Asked, answer: Result<Answer>, fx: &mut Effects) {
        match (why, answer) {
            (Asked::DrawingList(part), Ok(a)) => {
                if self.part.as_deref() == Some(&part) {
                    let list = crate::core::drawings::List::from_answer(&part, &a.result);
                    // A drawing or sheet that went: the first left.
                    if let Some((d, k)) = &self.chosen
                        && !list
                            .entries
                            .iter()
                            .any(|e| &e.drawing == d && e.sheets.iter().any(|(s, _)| s == k))
                    {
                        self.chosen = None;
                        self.sheet = None;
                        self.camera = None;
                        // Nor is a refused write of it made again.
                        self.write_again();
                    }
                    self.list = Some(list);
                    fx.then(Then::ReadDrawingSheet);
                }
            }
            (Asked::DrawingList(_), Err(e)) => {
                self.wrote = None;
                self.error = Some(e);
            }
            (Asked::DrawingsAll, Ok(a)) => {
                let mut drawn: BTreeMap<String, Vec<(String, String, bool)>> = BTreeMap::new();
                for d in a.result["drawings"].as_array().into_iter().flatten() {
                    let (Some(p), Some(id)) = (d["part"].as_str(), d["drawing"].as_str()) else {
                        continue;
                    };
                    drawn.entry(p.to_owned()).or_default().push((
                        id.to_owned(),
                        d["name"].as_str().unwrap_or("").to_owned(),
                        d.get("error").is_some(),
                    ));
                }
                if drawn != self.drawing_rows {
                    self.drawing_rows = drawn;
                    self.rows_rev += 1;
                    fx.redraw();
                }
            }
            (Asked::DrawingsAll, Err(_)) => {}
            (Asked::DrawingSheet(part, drawing, sheet), r) => {
                let current =
                    self.part.as_deref() == Some(&part) && self.chosen == Some((drawing, sheet));
                if current {
                    self.loading = false;
                    match r {
                        Ok(a) => {
                            self.sheet = crate::core::drawings::Sheet::from_answer(&a.result);
                            if let Some((ops, form)) = self.write_again() {
                                fx.then(Then::WriteDrawing(ops, form));
                            }
                            self.settle_form();
                            // What was chosen, chosen again in what was read:
                            // a form reads the file as it is now.
                            let keep = self.selected.take();
                            if !self.form.as_ref().is_some_and(|f| f.dirty()) {
                                self.choose(keep);
                            } else {
                                self.selected = keep;
                                self.rebase_form();
                            }
                        }
                        Err(e) => {
                            // A refused write waiting for this reading
                            // isn't made again.
                            self.wrote = None;
                            self.error = Some(e);
                        }
                    }
                }
            }
            (Asked::DrawingWrite, r) => {
                self.saving = false;
                match r {
                    Ok(a) => {
                        // The form is settled against what is read now.
                        if let Some(w) = &mut self.wrote {
                            w.saved_at = a.result["revision"].as_str().map(str::to_owned);
                            w.saved_at.get_or_insert_default();
                        }
                        fx.then(Then::ReadDrawingSheet);
                    }
                    Err(e) if e.code == Code::Conflict => {
                        // Read it again: written again if nobody changed the
                        // drawing itself, else said; what was typed stays.
                        if let Some(w) = &mut self.wrote {
                            w.refused = true;
                        } else {
                            // The tile has shown another part since.
                            self.error = Some(e);
                        }
                        fx.then(Then::ReadDrawingList);
                    }
                    Err(e) => {
                        self.wrote = None;
                        self.error = Some(e);
                        fx.then(Then::ReadDrawingSheet);
                    }
                }
            }
        }
    }
}
